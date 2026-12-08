//! Chat logic behind the Chat page, independent of Tauri so it can be tested against a fake
//! Ollama. [`crate::chat_bridge`] wraps each method in a Tauri command.
//!
//! Ported from LOCAL's `server/routes/chat-stream.js` and `chats.js`: send, edit the last
//! message, regenerate and stop, with the same persistence order, the same history sent to
//! Ollama, the same stored assistant message and the same plain-English errors. The webview
//! contract is `docs/architecture/2026-12-09-phase2c-chat-contract.md`.
//!
//! A turn: the user message is saved, `start` is sent, the turn streams on its own thread
//! (`stream_chat` blocks), the assistant message is saved (stopped and failed replies too) and
//! `saved` is sent. One turn per chat at a time; each holds a [`CancelToken`] for `stop`.
//!
//! Since 2d-1 a turn uses the settings as LOCAL's `resolveModel` and `makeRequest` do: the
//! default model when none is named, the system prompt, the model's thinking switch and its
//! generation options (see [`crate::settings_service::resolve_setup`]).
//!
//! Since 2d-2 a message may carry attachments (upload ids, LOCAL's `resolveNewAttachments`
//! and `markSent`); the history sent to Ollama includes their text and images
//! ([`crate::upload_service::expand_history`]). Uploads live beside the chats, in
//! `<data>/uploads`.

use crate::applog::Logger;
use crate::settings_service::{Setup, resolve_setup};
use crate::upload_service::{self, ALREADY_SENT, MISSING};
use observatory_chats::{
    AssistantReply, Chat, ChatError, ChatStore, ChatSummary, JsonObject, JsonValue, Message,
    SentMark, SettingsStore, UploadStore, default_title, is_valid_chat_id, is_valid_message_id,
    new_message_id, now_iso,
};
use observatory_ollama::{
    CancelToken, ChatEvent, ChatRequestInput, FinishReason, OllamaClient, OllamaError,
    StreamConfig, TurnStats, build_chat_request,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

/// LOCAL's `MAX_MESSAGE_CHARS`.
pub const MAX_MESSAGE_CHARS: usize = 200_000;
/// LOCAL's `MAX_TITLE_CHARS`.
pub const MAX_TITLE_CHARS: usize = 120;
/// LOCAL's limit on search text.
pub const MAX_SEARCH_CHARS: usize = 200;

pub const BUSY: &str = "A reply is already being written in this chat";
pub const NOT_FOUND: &str = "Chat not found";
pub const ONLY_LAST: &str = "Only your last message can be edited";
pub const NOTHING_TO_REGENERATE: &str = "Nothing to regenerate";

/// Receives the turn's stream events (`start`, Ollama's turn events, `saved`), in order.
pub type Sink = Box<dyn FnMut(Value) + Send>;

/// One row of the chat list as the webview gets it (snake_case, per the contract).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SummaryDto {
    pub id: String,
    pub title: String,
    pub model: String,
    pub updated_at: String,
    pub created_at: String,
    pub message_count: usize,
    pub snippet: Option<String>,
}

impl From<ChatSummary> for SummaryDto {
    fn from(s: ChatSummary) -> Self {
        Self {
            id: s.id,
            title: s.title,
            model: s.model,
            updated_at: s.updated_at,
            created_at: s.created_at,
            message_count: s.message_count,
            snippet: s.snippet,
        }
    }
}

fn summary_of(chat: &Chat) -> SummaryDto {
    chat.summary().into()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ModelInfo {
    pub name: String,
    pub size_bytes: Option<u64>,
    pub family: Option<String>,
    pub parameter_size: Option<String>,
    pub quantization: Option<String>,
}

/// `chat_models`' answer. Ollama being off is an answer, not an error.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ModelsReply {
    pub reachable: bool,
    pub version: Option<String>,
    pub models: Vec<ModelInfo>,
    pub error: Option<String>,
}

type Running = Arc<Mutex<HashMap<String, CancelToken>>>;

/// A panic elsewhere never leaves the running-turn map half changed, so carry on.
fn lock(running: &Running) -> MutexGuard<'_, HashMap<String, CancelToken>> {
    running
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Marks a chat busy while it lives; removes the mark when dropped, including on panic.
struct TurnGuard {
    running: Running,
    chat_id: String,
    cancel: CancelToken,
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        lock(&self.running).remove(&self.chat_id);
    }
}

/// Everything a turn needs once its chat is ready (user message saved, or reply dropped).
struct TurnPlan {
    chat: Chat,
    setup: Setup,
    guard: TurnGuard,
    user_message: Option<Message>,
    replaced_id: Option<String>,
}

pub struct ChatService {
    store: ChatStore,
    uploads: UploadStore,
    settings: Arc<SettingsStore>,
    client: OllamaClient,
    config: StreamConfig,
    running: Running,
    /// Where turns are logged (ids, model, timings, counts; never any text).
    log: Option<Arc<Logger>>,
}

fn store_error(e: ChatError) -> String {
    e.to_string()
}

/// JavaScript's `String.length`: UTF-16 units.
pub(crate) fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

pub(crate) fn js_is_blank(s: &str) -> bool {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .is_empty()
}

/// LOCAL's `v.text`: too long, then empty (unless allowed).
pub(crate) fn check_text(
    value: &str,
    name: &str,
    max: usize,
    allow_empty: bool,
) -> Result<(), String> {
    if js_len(value) > max {
        return Err(format!("{name} is too long (max {max} characters)"));
    }
    if !allow_empty && js_is_blank(value) {
        return Err(format!("{name} is empty"));
    }
    Ok(())
}

/// LOCAL's `messageText`: may be empty only when files are attached.
fn check_message(value: &str, has_files: bool) -> Result<(), String> {
    if has_files && value.is_empty() {
        return Ok(());
    }
    check_text(value, "Message", MAX_MESSAGE_CHARS, has_files)
}

fn check_chat_id(id: &str) -> Result<(), String> {
    if is_valid_chat_id(id) {
        Ok(())
    } else {
        Err("Invalid chat id".to_owned())
    }
}

/// LOCAL's model-name rule: `^[A-Za-z0-9][A-Za-z0-9._\-:/]{0,199}$` and no `..`.
pub fn check_model_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
    let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || "._-:/".contains(c));
    if first_ok && rest_ok && name.len() <= 200 && !name.contains("..") {
        Ok(())
    } else {
        Err("Invalid model name".to_owned())
    }
}

fn attachment_name(a: &JsonValue) -> String {
    a.as_object()
        .and_then(|o| o.get("name"))
        .and_then(JsonValue::as_str)
        .unwrap_or("file")
        .to_owned()
}

/// The text a title is made from: the message, or the attached files' names.
fn title_source(content: &str, attachments: &[JsonValue]) -> String {
    if content.is_empty() {
        attachments
            .iter()
            .map(attachment_name)
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        content.to_owned()
    }
}

/// LOCAL's stored stats: its `streamChat` keys, in its order (`contextLimit` is added when the
/// message is built).
pub fn stats_object(stats: &TurnStats) -> JsonObject {
    let mut o = JsonObject::new();
    o.insert("doneReason", stats.done_reason.clone());
    o.insert("promptTokens", stats.prompt_tokens);
    o.insert("outputTokens", stats.output_tokens);
    o.insert("totalMs", stats.total_ms);
    o.insert("evalMs", stats.eval_ms);
    o
}

/// Observatory's own measurements, stored after LOCAL's keys (and after `contextLimit`).
/// Speed is rounded to 0.01 tokens per second.
pub fn extra_stats_object(stats: &TurnStats) -> JsonObject {
    let mut o = JsonObject::new();
    o.insert("timeToFirstTokenMs", stats.time_to_first_token_ms);
    // Written as JavaScript would: a whole number without a fraction, so the reply in the
    // `saved` event and the one read back from disk are the same value.
    let rate = stats
        .decode_tokens_per_sec
        .map(|r| (r * 100.0).round() / 100.0)
        .map(|r| {
            if r.fract() == 0.0 && r < 1e15 {
                JsonValue::from(r as u64)
            } else {
                JsonValue::from(r)
            }
        });
    o.insert("decodeTokensPerSec", rate);
    o.insert("loadMs", stats.load_ms);
    o.insert("promptEvalMs", stats.prompt_eval_ms);
    o
}

/// `n.toLocaleString('en-GB')` for whole numbers: `8,192`.
fn en_gb(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The stored error for a failed reply, with LOCAL's wording for an over-long chat.
fn failure_text(error: Option<&OllamaError>, context_limit: Option<u64>) -> String {
    let message = error.map(|e| e.message.as_str()).unwrap_or_default();
    if message
        .to_lowercase()
        .contains("longer than the context length")
    {
        let limit = context_limit
            .map(|n| format!(" ({} tokens)", en_gb(n)))
            .unwrap_or_default();
        return format!(
            "This is too long for the model's memory{limit}. Attach a smaller file or just the \
             pages you need, or start a new chat. A long book needs to be split into parts."
        );
    }
    if message.is_empty() {
        "Something went wrong".to_owned()
    } else {
        message.to_owned()
    }
}

fn message_json(m: &Message) -> Value {
    serde_json::to_value(m.fields()).unwrap_or(Value::Null)
}

impl ChatService {
    pub fn new(
        store: ChatStore,
        settings: Arc<SettingsStore>,
        client: OllamaClient,
        config: StreamConfig,
    ) -> Self {
        // `<data>/chats` → `<data>/uploads`, as LOCAL keeps them.
        let uploads = UploadStore::new(store.dir().parent().unwrap_or(store.dir()));
        Self {
            store,
            uploads,
            settings,
            client,
            config,
            running: Arc::default(),
            log: None,
        }
    }

    /// Logs every finished turn to `log`.
    pub fn with_logger(mut self, log: Arc<Logger>) -> Self {
        self.log = Some(log);
        self
    }

    #[cfg(test)]
    pub fn store(&self) -> &ChatStore {
        &self.store
    }

    /// Attached files (the upload commands use the same store).
    pub fn uploads(&self) -> &UploadStore {
        &self.uploads
    }

    // ---- Models and the chat list -------------------------------------------------------

    /// Installed local models. Never an error: when Ollama is off, `reachable` is false.
    pub fn models(&self) -> ModelsReply {
        let version = match self.client.version() {
            Ok(v) => v,
            Err(e) => {
                return ModelsReply {
                    reachable: false,
                    version: None,
                    models: Vec::new(),
                    error: Some(e.message),
                };
            }
        };
        let (models, error) = match self.client.list_models() {
            Ok(list) => (list, None),
            Err(e) => (Vec::new(), Some(e.message)),
        };
        ModelsReply {
            reachable: true,
            version,
            models: models
                .into_iter()
                .map(|m| ModelInfo {
                    name: m.name,
                    size_bytes: m.size,
                    family: m.family,
                    parameter_size: m.parameter_size,
                    quantization: m.quantization,
                })
                .collect(),
            error,
        }
    }

    /// Every chat newest first, or with a query, LOCAL's search (title or message text).
    pub fn list(&self, query: Option<&str>) -> Result<Vec<SummaryDto>, String> {
        let list = match query {
            Some(q) => {
                check_text(q, "Search", MAX_SEARCH_CHARS, true)?;
                self.store.search(q)
            }
            None => self.store.list(),
        }
        .map_err(store_error)?;
        Ok(list.into_iter().map(Into::into).collect())
    }

    /// `{ chat, busy }`: the chat as stored (or `null`) and whether a reply is being written
    /// in it right now (LOCAL's `GET /api/chats/:id`).
    pub fn get(&self, id: &str) -> Result<Value, String> {
        check_chat_id(id)?;
        let chat = self
            .store
            .get(id)
            .map_err(store_error)?
            .map_or(Value::Null, |c| c.to_value().to_serde_json());
        Ok(json!({ "chat": chat, "busy": self.is_busy(id) }))
    }

    /// Whether a reply is being written in this chat.
    pub fn is_busy(&self, chat_id: &str) -> bool {
        lock(&self.running).contains_key(chat_id)
    }

    /// A new empty chat. An empty model name is allowed (no model chosen yet).
    pub fn create(&self, model: &str) -> Result<Value, String> {
        if !model.is_empty() {
            check_model_name(model)?;
        }
        let chat = self.store.create(model).map_err(store_error)?;
        Ok(chat.to_value().to_serde_json())
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<SummaryDto, String> {
        check_chat_id(id)?;
        check_text(title, "Title", MAX_TITLE_CHARS, false)?;
        let chat = self.store.rename(id, title).map_err(store_error)?;
        chat.map(|c| summary_of(&c))
            .ok_or_else(|| NOT_FOUND.to_owned())
    }

    /// Deletes a chat, stopping its reply first if one is running. `false` if it did not exist.
    /// Its attached files go with it (LOCAL's `deleteForChat`).
    pub fn delete(&self, id: &str) -> Result<bool, String> {
        check_chat_id(id)?;
        self.stop(id);
        let deleted = self.store.delete(id).map_err(store_error)?;
        // The chat is gone either way; a file that could not be removed is only disk space.
        let _ = self.uploads.delete_for_chat(id);
        Ok(deleted)
    }

    /// Stops the chat's running reply. `true` if one was running.
    pub fn stop(&self, chat_id: &str) -> bool {
        match lock(&self.running).get(chat_id) {
            Some(cancel) => {
                cancel.cancel();
                true
            }
            None => false,
        }
    }

    // ---- Turns --------------------------------------------------------------------------

    /// Marks the chat busy, or refuses if a reply is already being written in it.
    fn claim(&self, chat_id: &str) -> Result<TurnGuard, String> {
        let mut running = lock(&self.running);
        if running.contains_key(chat_id) {
            return Err(BUSY.to_owned());
        }
        let cancel = CancelToken::new();
        running.insert(chat_id.to_owned(), cancel.clone());
        Ok(TurnGuard {
            running: Arc::clone(&self.running),
            chat_id: chat_id.to_owned(),
            cancel,
        })
    }

    /// LOCAL's `resolveModel`: the named model (or the default one from the settings when the
    /// name is empty) must be valid, installed and local; the settings decide the system
    /// prompt, thinking and generation options.
    fn resolve_model(&self, requested: &str) -> Result<Setup, String> {
        let settings = self.settings.get().map_err(store_error)?;
        let model = if requested.is_empty() {
            settings.model()
        } else {
            requested
        };
        check_model_name(model)?;
        let details = self.client.model_details(model).map_err(|e| e.message)?;
        Ok(resolve_setup(&settings, details))
    }

    /// Sends a message without files (creating the chat when `chat_id` is `None`) and starts
    /// the reply. Returns the `start` event once it has been sent. The app itself calls
    /// [`Self::send_with_files`].
    #[cfg(test)]
    pub fn send(
        self: &Arc<Self>,
        chat_id: Option<&str>,
        content: &str,
        model: &str,
        sink: Sink,
    ) -> Result<Value, String> {
        self.send_with_files(chat_id, content, model, &[], sink)
    }

    /// [`Self::send`] with attachments (upload ids), as LOCAL's send route: the files are
    /// checked first, the message may then be empty, the files are marked sent in this chat
    /// and the message stores their public descriptions.
    pub fn send_with_files(
        self: &Arc<Self>,
        chat_id: Option<&str>,
        content: &str,
        model: &str,
        attachments: &[String],
        sink: Sink,
    ) -> Result<Value, String> {
        let files = upload_service::resolve_new(&self.uploads, attachments)?;
        check_message(content, !files.is_empty())?;
        let setup = self.resolve_model(model)?;
        let chat = match chat_id {
            None => self
                .store
                .create(&setup.details.name)
                .map_err(store_error)?,
            Some(id) => {
                check_chat_id(id)?;
                self.store
                    .get(id)
                    .map_err(store_error)?
                    .ok_or_else(|| NOT_FOUND.to_owned())?
            }
        };
        let guard = self.claim(chat.id())?;
        let mut metas = Vec::with_capacity(files.len());
        for file in &files {
            match self
                .uploads
                .mark_sent(file.id(), chat.id())
                .map_err(store_error)?
            {
                SentMark::Marked(upload) => metas.push(JsonValue::Object(upload.public_meta())),
                SentMark::Missing => return Err(MISSING.to_owned()),
                SentMark::AlreadySent => return Err(ALREADY_SENT.to_owned()),
            }
        }
        let title = default_title(&title_source(content, &metas));
        let message = Message::user(content, metas);
        let saved = message.clone();
        let chat = self
            .store
            .update(chat.id(), move |c| {
                c.messages_mut().push(saved);
                let users = c.messages().iter().filter(|m| m.role() == "user").count();
                if !c.title_set_by_user() && users == 1 {
                    c.set_title(&title);
                }
                true
            })
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        self.start_turn(
            TurnPlan {
                chat,
                setup,
                guard,
                user_message: Some(message),
                replaced_id: None,
            },
            sink,
        )
    }

    /// Replaces the last user message (dropping its reply) and answers it again.
    pub fn edit(
        self: &Arc<Self>,
        chat_id: &str,
        message_id: &str,
        content: &str,
        model: &str,
        sink: Sink,
    ) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        if !is_valid_message_id(message_id) {
            return Err("Invalid message id".to_owned());
        }
        let setup = self.resolve_model(model)?;
        let guard = self.claim(chat_id)?;
        let mut problem: Option<String> = None;
        let mut new_message: Option<Message> = None;
        let chat = self
            .store
            .update(chat_id, |c| {
                let last_user = c.messages().iter().rposition(|m| m.role() == "user");
                let Some(index) = last_user.filter(|&i| c.messages()[i].id() == message_id) else {
                    problem = Some(ONLY_LAST.to_owned());
                    return false;
                };
                // The edited message keeps the files that were attached to it.
                let files = c.messages()[index].attachments().to_vec();
                if let Err(e) = check_message(content, !files.is_empty()) {
                    problem = Some(e);
                    return false;
                }
                let message = Message::user(content, files.clone());
                c.messages_mut().truncate(index);
                c.messages_mut().push(message.clone());
                if !c.title_set_by_user() && index == 0 {
                    c.set_title(&default_title(&title_source(content, &files)));
                }
                new_message = Some(message);
                true
            })
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        if let Some(problem) = problem {
            return Err(problem);
        }
        self.start_turn(
            TurnPlan {
                chat,
                setup,
                guard,
                user_message: new_message,
                replaced_id: Some(message_id.to_owned()),
            },
            sink,
        )
    }

    /// Drops a trailing reply and answers the last user message again.
    pub fn regenerate(
        self: &Arc<Self>,
        chat_id: &str,
        model: &str,
        sink: Sink,
    ) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        let setup = self.resolve_model(model)?;
        if self.store.get(chat_id).map_err(store_error)?.is_none() {
            return Err(NOT_FOUND.to_owned());
        }
        let guard = self.claim(chat_id)?;
        let mut problem = false;
        let mut removed_id: Option<String> = None;
        let chat = self
            .store
            .update(chat_id, |c| {
                let Some(last) = c.messages().last() else {
                    problem = true;
                    return false;
                };
                if last.role() == "assistant" {
                    removed_id = Some(last.id().to_owned());
                    c.messages_mut().pop();
                }
                if c.messages().last().map(Message::role) != Some("user") {
                    problem = true;
                    return false;
                }
                true
            })
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        if problem {
            return Err(NOTHING_TO_REGENERATE.to_owned());
        }
        self.start_turn(
            TurnPlan {
                chat,
                setup,
                guard,
                user_message: None,
                replaced_id: removed_id,
            },
            sink,
        )
    }

    /// Sends `start`, then streams and saves the reply on its own thread.
    fn start_turn(self: &Arc<Self>, plan: TurnPlan, mut sink: Sink) -> Result<Value, String> {
        let setup = &plan.setup;
        let request = build_chat_request(&ChatRequestInput {
            model: setup.details.name.clone(),
            history: upload_service::expand_history(
                &self.uploads,
                &plan.chat,
                setup.details.vision,
            ),
            system_prompt: Some(setup.system_prompt.clone()),
            think: setup.think,
            supports_thinking: setup.details.thinking,
            options: setup.options.clone(),
            ..ChatRequestInput::default()
        });
        let assistant_id = new_message_id();
        let start = json!({
            "type": "start",
            "chat": summary_of(&plan.chat),
            "userMessage": plan.user_message.as_ref().map(message_json),
            "replacedId": plan.replaced_id,
            "assistantId": assistant_id,
        });
        sink(start.clone());
        let service = Arc::clone(self);
        let chat_id = plan.chat.id().to_owned();
        std::thread::Builder::new()
            .name("chat-turn".to_owned())
            .spawn(move || {
                service.run_turn(
                    &chat_id,
                    &request,
                    plan.setup,
                    plan.guard,
                    assistant_id,
                    sink,
                );
            })
            .map_err(|e| format!("Could not start the reply: {e}"))?;
        Ok(start)
    }

    /// One log line per turn: ids, how it ended, timings and token counts. Never the text of
    /// the message or the reply, and for a failure only its kind.
    fn log_turn(
        &self,
        chat_id: &str,
        model: &str,
        wall_ms: u128,
        outcome: &observatory_ollama::TurnOutcome,
    ) {
        let Some(log) = &self.log else { return };
        let s = &outcome.stats;
        let n = |v: Option<u64>| v.map_or_else(|| "-".to_owned(), |v| v.to_string());
        let rate = s
            .decode_tokens_per_sec
            .map_or_else(|| "-".to_owned(), |r| format!("{r:.1}"));
        let failure = outcome
            .error
            .as_ref()
            .map(|e| format!(" error_kind={:?}", e.kind))
            .unwrap_or_default();
        let line = format!(
            "chat turn: chat={chat_id} model={model} finish={:?} wall_ms={wall_ms} ttft_ms={} total_ms={} load_ms={} prompt_eval_ms={} eval_ms={} prompt_tokens={} output_tokens={} tokens_per_sec={rate}{failure}",
            outcome.reason,
            n(s.time_to_first_token_ms),
            n(s.total_ms),
            n(s.load_ms),
            n(s.prompt_eval_ms),
            n(s.eval_ms),
            n(s.prompt_tokens),
            n(s.output_tokens),
        );
        if outcome.reason == FinishReason::Failed {
            log.warn(&line);
        } else {
            log.info(&line);
        }
    }

    fn run_turn(
        &self,
        chat_id: &str,
        request: &Value,
        setup: Setup,
        guard: TurnGuard,
        assistant_id: String,
        mut sink: Sink,
    ) {
        let started_at = now_iso();
        let started = Instant::now();
        let mut content = String::new();
        let mut thinking = String::new();
        let outcome = self
            .client
            .stream_chat(request, &guard.cancel, &self.config, |event| {
                match &event {
                    ChatEvent::TextDelta { text } => content.push_str(text),
                    ChatEvent::ReasoningDelta { text } => thinking.push_str(text),
                    _ => {}
                }
                sink(serde_json::to_value(&event).unwrap_or(Value::Null));
            });

        self.log_turn(
            chat_id,
            &setup.details.name,
            started.elapsed().as_millis(),
            &outcome,
        );

        // As LOCAL: stats only when Ollama finished the reply; a stop keeps the partial text.
        let context_limit = setup.context_limit;
        let details = setup.details;
        let (stopped, error, stats) = match outcome.reason {
            FinishReason::Completed | FinishReason::MaxTokens => {
                (false, None, Some(stats_object(&outcome.stats)))
            }
            FinishReason::Cancelled => (true, None, None),
            FinishReason::Failed => (
                false,
                Some(failure_text(outcome.error.as_ref(), context_limit)),
                None,
            ),
        };
        let message = Message::assistant(AssistantReply {
            id: assistant_id,
            content,
            thinking,
            model: details.name.clone(),
            think: if details.thinking {
                JsonValue::Bool(setup.think)
            } else {
                JsonValue::Null
            },
            created_at: started_at,
            stopped,
            error,
            stats,
            context_limit,
            extra_stats: extra_stats_object(&outcome.stats),
            ..AssistantReply::default()
        });
        let to_save = message.clone();
        let saved = self.store.update(chat_id, move |c| {
            c.messages_mut().push(to_save);
            c.set_model(&details.name);
            true
        });
        // The reply is on disk: the chat is free for the next turn before the UI hears so.
        drop(guard);
        match saved {
            Ok(Some(chat)) => sink(json!({
                "type": "saved",
                "message": message_json(&message),
                "chat": summary_of(&chat),
            })),
            // Deleted while the reply was being written: there is nothing to save it into.
            Ok(None) => {}
            Err(e) => {
                let text = format!("Could not save the reply in chat {chat_id}: {e}");
                eprintln!("{text}");
                if let Some(log) = &self.log {
                    log.error(&text);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "chat_service_tests.rs"]
mod tests;
