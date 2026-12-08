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
use crate::dev_tools::{self, js_slice};
use crate::request_record::{self, RequestRecord, Round};
use crate::settings_service::{Setup, resolve_setup};
use crate::skills_session::{
    LOAD_SKILL, MAX_LOADS_PER_REPLY, SkillAudit, SkillSession, Where, load_skill_definition,
    prepare_skills, strip_slash,
};
use crate::skills_store::SkillStore;
use crate::tool_permissions::assert_request_allowed;
use crate::upload_service::{self, ALREADY_SENT, MISSING};
use observatory_chats::{
    AssistantReply, Chat, ChatError, ChatStore, ChatSummary, JsonObject, JsonValue, Message,
    SentMark, SettingsStore, UploadStore, default_title, is_valid_chat_id, is_valid_message_id,
    new_message_id, now_iso,
};
use observatory_ollama::{
    CancelToken, ChatEvent, ChatRequestInput, FinishReason, HistoryMessage, MAX_REPLY_BYTES,
    OllamaClient, OllamaError, StreamConfig, TurnStats, build_chat_request,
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
    /// Observatory's own: pinned to the top of the list (`pinned: true` in the chat file).
    pub pinned: bool,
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
            pinned: s.pinned,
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
    /// Skills for this reply (a `/name` was checked before anything was saved).
    skills: SkillSession,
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
    /// `<data>/skills`, re-read for every reply.
    skills: Arc<SkillStore>,
    /// `<data>/skills-audit.jsonl`.
    audit: Arc<SkillAudit>,
    /// Lookups waiting for the owner's Allow or Deny, by chat id ("Ask before each lookup").
    asks: ask::Asks,
    /// How long a lookup waits for an answer before it counts as denied.
    ask_timeout: std::time::Duration,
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
pub(crate) fn en_gb(n: u64) -> String {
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
        let data_dir = store.dir().parent().unwrap_or(store.dir()).to_path_buf();
        let uploads = UploadStore::new(&data_dir);
        Self {
            store,
            uploads,
            skills: Arc::new(SkillStore::new(data_dir.join("skills"))),
            audit: Arc::new(SkillAudit::new(&data_dir)),
            asks: Arc::default(),
            ask_timeout: ask::ASK_TIMEOUT,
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

    /// The skills folder and audit log (the Skills page uses the same ones).
    pub fn skills_parts(&self) -> (Arc<SkillStore>, Arc<SkillAudit>) {
        (Arc::clone(&self.skills), Arc::clone(&self.audit))
    }

    /// The settings and Ollama (the Skills and Developer pages use the same ones).
    pub fn settings_store(&self) -> Arc<SettingsStore> {
        Arc::clone(&self.settings)
    }

    pub fn client(&self) -> OllamaClient {
        self.client.clone()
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
        Ok(json!({ "chat": chat, "busy": self.is_busy(id), "asking": self.asking(id) }))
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
        // A /name that isn't a turned-on skill is refused before anything is saved.
        let skills = self.skills_for(&setup, content, chat_id)?;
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
                skills,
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
        let skills = self.skills_for(&setup, content, Some(chat_id))?;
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
                skills,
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
        let existing = self
            .store
            .get(chat_id)
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        let last_user_text = existing
            .messages()
            .iter()
            .rev()
            .find(|m| m.role() == "user")
            .map(|m| m.content().to_owned())
            .unwrap_or_default();
        let skills = self.skills_for(&setup, &last_user_text, Some(chat_id))?;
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
                skills,
            },
            sink,
        )
    }

    /// Sets up skills for a reply (LOCAL's `skillsFor`): a `/name` that isn't a turned-on skill
    /// is refused here, before anything is saved.
    fn skills_for(
        &self,
        setup: &Setup,
        slash_text: &str,
        chat_id: Option<&str>,
    ) -> Result<SkillSession, String> {
        prepare_skills(
            &self.skills,
            Some(Arc::clone(&self.audit)),
            &setup.settings,
            setup.details.tools,
            setup.context_limit,
            Some(slash_text),
            Where {
                place: "chat".to_owned(),
                chat_id: chat_id.filter(|id| is_valid_chat_id(id)).map(str::to_owned),
                model: setup.details.name.clone(),
                mode: if setup.developer { "developer" } else { "chat" }.to_owned(),
            },
        )
    }

    /// One request of a reply (LOCAL's `makeRequest`), checked against what the mode allows.
    fn make_request(
        run: &TurnRun,
        extra: &[Value],
        dev_tools: bool,
        skill_tool: bool,
    ) -> Result<Value, String> {
        let setup = &run.setup;
        let mut tools = if dev_tools {
            dev_tools::tool_definitions()
        } else {
            Vec::new()
        };
        if skill_tool {
            tools.push(load_skill_definition(&run.skills.names()));
        }
        let request = build_chat_request(&ChatRequestInput {
            model: setup.details.name.clone(),
            history: run.history.clone(),
            system_prompt: Some(run.system_prompt.clone()),
            think: setup.think,
            supports_thinking: setup.details.thinking,
            options: setup.options.clone(),
            tools,
            extra_messages: extra.to_vec(),
        });
        let mode = if setup.developer { "developer" } else { "chat" };
        assert_request_allowed(mode, &request, run.skills.active())?;
        Ok(request)
    }

    /// Sends `start` (and any `/name` skill record), then streams and saves the reply on its
    /// own thread. LOCAL's `generate` up to its first request.
    fn start_turn(self: &Arc<Self>, plan: TurnPlan, mut sink: Sink) -> Result<Value, String> {
        let TurnPlan {
            chat,
            setup,
            guard,
            user_message,
            replaced_id,
            mut skills,
        } = plan;
        let started_at = now_iso();
        // The model's copy of the last user message loses its /name prefix (the saved one
        // keeps it).
        let mut model_copy = chat.clone();
        if let Some(slash) = skills.slash.clone()
            && let Some(last) = model_copy
                .messages_mut()
                .iter_mut()
                .rev()
                .find(|m| m.role() == "user")
        {
            let stripped = strip_slash(last.content(), &slash);
            last.set_content(&stripped);
        }
        let history =
            upload_service::expand_history(&self.uploads, &model_copy, setup.details.vision);

        // Budget first: the chat so far, then /name's skill only if it fits.
        let base_chars = chars_of_history(&history) + js_len(&compose_system_prompt(&setup, ""));
        skills.place.chat_id = Some(chat.id().to_owned());
        skills.fit_chat(base_chars); // a nearly full chat drops the skill list, then CORE
        if let Some(slash) = skills.slash.clone() {
            skills.load_by_slash(&slash.name);
        }
        let skill_block = skills.system_block();
        let system_prompt = compose_system_prompt(&setup, &skill_block);

        let mut parts = Vec::new();
        if setup.developer {
            parts.push((
                "Developer mode".to_owned(),
                js_len(&developer_lines(&setup.folders, setup.max_lookups)),
            ));
        }
        parts.extend(skills.block_parts());
        if !setup.system_prompt.is_empty() {
            parts.push((
                "Your custom instructions".to_owned(),
                js_len(&setup.system_prompt),
            ));
        }
        let record = RequestRecord {
            started_at: started_at.clone(),
            model: setup.details.name.clone(),
            think: setup.details.thinking.then_some(setup.think),
            options: setup.options.clone(),
            mode: if setup.developer { "developer" } else { "chat" }.to_owned(),
            system_text: system_prompt.clone(),
            system_parts: parts,
            system_note: skills.trimmed().map(str::to_owned),
            messages: request_record::describe_messages(
                &chat,
                &history,
                &self.uploads,
                setup.details.vision,
            ),
            context_limit: setup.context_limit,
            vision: setup.details.vision,
            slash: skills.slash.as_ref().map(|s| s.name.clone()),
            ..RequestRecord::default()
        };
        let dev = setup.developer;
        let skill_tool = skills.can_offer_tool();
        let mut run = TurnRun {
            chat_id: chat.id().to_owned(),
            history,
            system_prompt,
            base_chars,
            setup,
            skills,
            record,
            started_at,
            assistant_id: new_message_id(),
            request: Value::Null,
        };
        // Built up front so a refused request fails before streaming.
        run.request = Self::make_request(&run, &[], dev, skill_tool)?;
        run.record.note_tools(&run.request);

        let start = json!({
            "type": "start",
            "chat": summary_of(&chat),
            "userMessage": user_message.as_ref().map(message_json),
            "replacedId": replaced_id,
            "assistantId": run.assistant_id,
        });
        sink(start.clone());
        for record in &run.skills.records {
            // /name, before the answer.
            sink(json!({ "type": "skill", "skill": record_json(record) }));
        }
        let service = Arc::clone(self);
        std::thread::Builder::new()
            .name("chat-turn".to_owned())
            .spawn(move || service.run_turn(run, guard, sink))
            .map_err(|e| format!("Could not start the reply: {e}"))?;
        Ok(start)
    }

    /// One log line per request: ids, how it ended, timings and token counts. Never the text
    /// of the message or the reply, and for a failure only its kind.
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

    /// LOCAL's `generate` from the first request: ask, run any read-only lookups or skill loads
    /// the model requests, ask again, until it answers. After the limits it is asked once more
    /// without tools, so it must answer. Then the reply is saved.
    fn run_turn(&self, mut run: TurnRun, guard: TurnGuard, mut sink: Sink) {
        let started = Instant::now();
        let cancel = guard.cancel.clone();
        let mut content = String::new();
        let mut thinking = String::new();
        let mut lookups: Vec<JsonValue> = Vec::new();
        let mut extra: Vec<Value> = Vec::new();
        let mut last_good: Option<TurnStats> = None;
        let mut stopped = false;
        let mut error: Option<String> = None;
        let mut final_reason = FinishReason::Completed;
        let mut final_stats = TurnStats::default();
        let with_tools = run.request.get("tools").is_some();
        let max_lookups = usize::try_from(run.setup.max_lookups).unwrap_or(usize::MAX);
        // Security review 2026-12-09: every tool call counts, unknown and refused ones too.
        let max_calls = max_tool_calls_per_reply(max_lookups);
        let mut calls_used = 0usize;
        let mut current = std::mem::take(&mut run.request);

        for round_no in 0usize.. {
            let round_started = Instant::now();
            let mut round = Round {
                tools_offered: current
                    .get("tools")
                    .and_then(Value::as_array)
                    .map(|t| request_record::tool_names(t))
                    .unwrap_or_default(),
                extra_messages: extra.len(),
                ..Round::default()
            };
            let mut calls: Vec<(String, Value)> = Vec::new();
            let outcome = self
                .client
                .stream_chat(&current, &cancel, &self.config, |event| match &event {
                    // One turn for the page, however many requests it takes.
                    ChatEvent::TurnStarted if round_no > 0 => {}
                    ChatEvent::TurnFinished { .. } => {}
                    ChatEvent::ToolCall { name, arguments } => {
                        calls.push((name.clone(), arguments.clone()));
                    }
                    _ => {
                        match &event {
                            ChatEvent::TextDelta { text } => content.push_str(text),
                            ChatEvent::ReasoningDelta { text } => thinking.push_str(text),
                            _ => {}
                        }
                        sink(serde_json::to_value(&event).unwrap_or(Value::Null));
                    }
                });
            self.log_turn(
                &run.chat_id,
                &run.setup.details.name,
                round_started.elapsed().as_millis(),
                &outcome,
            );
            round.ms = millis(round_started);
            round.stats = Some(outcome.stats.clone());
            round.finish = Some(outcome.reason);
            // Security review 2026-12-09: capped before anything is recorded or run.
            let dropped = limit_tool_calls(&mut calls, &mut calls_used, max_calls);
            round.tool_calls = calls
                .iter()
                .map(|(n, a)| request_record::call_value(n, a))
                .collect();
            if dropped > 0 {
                round.results.push(dropped_calls_result(dropped));
            }
            final_reason = outcome.reason;
            final_stats = outcome.stats.clone();
            match outcome.reason {
                FinishReason::Completed | FinishReason::MaxTokens => {
                    last_good = Some(outcome.stats.clone());
                }
                FinishReason::Cancelled => stopped = true,
                FinishReason::Failed => {
                    error = Some(failure_text(
                        outcome.error.as_ref(),
                        run.setup.context_limit,
                    ));
                }
            }
            // Security review 2026-12-09: the whole reply's text is capped too.
            if !stopped && error.is_none() && content.len() + thinking.len() > MAX_REPLY_BYTES {
                error = Some(reply_too_long());
                final_reason = FinishReason::Failed;
            }
            if stopped || error.is_some() {
                run.record.rounds.push(round);
                break;
            }
            if !with_tools || calls.is_empty() || round_no > max_lookups + MAX_LOADS_PER_REPLY {
                run.record.rounds.push(round);
                break;
            }

            let offered = round.tools_offered.clone();
            let calls: Vec<(String, Value)> = calls
                .into_iter()
                .map(|(name, args)| (name, parse_arguments(args)))
                .collect();
            // Only tools offered in THIS request are answered; anything else is refused.
            let known: Vec<&(String, Value)> = calls
                .iter()
                .filter(|(name, _)| offered.contains(name))
                .collect();
            if !known.is_empty() {
                extra.push(json!({
                    "role": "assistant",
                    "content": "",
                    "tool_calls": known.iter().map(|(name, args)| json!({ "function": { "name": name, "arguments": args } })).collect::<Vec<_>>(),
                }));
            }
            let known_count = known.len();
            let skill_offered = offered.iter().any(|n| n == LOAD_SKILL);
            for (name, args) in &calls {
                if name == LOAD_SKILL {
                    // Never a file read: a name from the list in, that skill's text out.
                    let answer = if skill_offered {
                        run.skills.load_by_tool(args)
                    } else {
                        run.skills.refuse_tool(args, SKILL_NOT_OFFERED)
                    };
                    sink(json!({ "type": "skill", "skill": record_json(&answer.record) }));
                    let skill_name = answer
                        .record
                        .get("name")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("?")
                        .to_owned();
                    let status = answer
                        .record
                        .get("status")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("refused")
                        .to_owned();
                    round.results.push(request_record::result_value(
                        LOAD_SKILL,
                        ("skill", &skill_name),
                        &status,
                        &answer.output,
                    ));
                    if skill_offered {
                        extra.push(json!({ "role": "tool", "tool_name": LOAD_SKILL, "content": answer.output }));
                    }
                    continue;
                }
                if !run.setup.developer {
                    continue; // chat mode never runs a file tool, whatever the model asks for
                }
                let id = new_message_id();
                let is_tool = dev_tools::TOOL_NAMES.contains(&name.as_str());
                let is_known = is_tool && offered.contains(name);
                // Security review 2026-12-09: unknown names count against the limit as well.
                let output = if (is_tool && !is_known) || lookups.len() >= max_lookups {
                    // Over the limit, or not offered in this request: never run.
                    let text = format!(
                        "Lookup limit reached ({} per reply). Answer now with what you have.",
                        run.setup.max_lookups
                    );
                    round.results.push(request_record::result_value(
                        name,
                        ("limit", "not run"),
                        "not run",
                        &text,
                    ));
                    text
                } else if let Some(refusal) = (is_known && run.setup.ask_lookups)
                    .then(|| self.ask_lookup(&run.chat_id, &id, name, args, &cancel, &mut sink))
                    .flatten()
                {
                    // "Ask before each lookup": not allowed, no answer in time, or stopped.
                    let lookup = ask::refused_lookup(&id, name, args, &refusal);
                    sink(json!({ "type": "lookup", "lookup": record_json(&lookup) }));
                    round.results.push(request_record::result_value(
                        name,
                        ("lookupId", &id),
                        "refused",
                        refusal.output,
                    ));
                    lookups.push(JsonValue::Object(lookup));
                    refusal.output.to_owned()
                } else {
                    if is_known {
                        let mut running = JsonObject::new();
                        running.insert("id", id.as_str());
                        running.insert("tool", name.as_str());
                        running.insert("args", JsonValue::from(args.clone()));
                        running.insert("status", "running");
                        sink(json!({ "type": "lookup", "lookup": record_json(&running) }));
                    }
                    // Unknown names come back refused.
                    let result =
                        dev_tools::run_tool_cancellable(&run.setup.folders, name, args, &cancel);
                    let output = result
                        .get("output")
                        .and_then(JsonValue::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let mut lookup = JsonObject::new();
                    lookup.insert("id", id.as_str());
                    for (k, v) in result.iter() {
                        if k == "output" {
                            lookup.insert("output", js_slice(&output, LOOKUP_OUTPUT_MAX));
                        } else {
                            lookup.insert(k, v.clone());
                        }
                    }
                    lookup.insert("status", "done");
                    sink(json!({ "type": "lookup", "lookup": record_json(&lookup) }));
                    let ok = result.get("ok").and_then(JsonValue::as_bool) == Some(true);
                    round.results.push(request_record::result_value(
                        name,
                        ("lookupId", &id),
                        if ok { "done" } else { "refused" },
                        &output,
                    ));
                    lookups.push(JsonValue::Object(lookup));
                    output
                };
                if cancel.is_cancelled() {
                    stopped = true;
                    break;
                }
                if is_known {
                    extra.push(json!({ "role": "tool", "tool_name": name, "content": output }));
                }
            }
            run.record.rounds.push(round);
            if stopped || cancel.is_cancelled() {
                stopped = true;
                final_reason = FinishReason::Cancelled;
                final_stats = TurnStats::default();
                break;
            }
            // Tool results count against the skills budget for any further load.
            run.skills
                .set_prompt_chars(run.base_chars + chars_of_extra(&extra));
            // At the limits, or if it only asked for tools it wasn't offered: one last answer,
            // no tools.
            let dev_next = run.setup.developer && known_count > 0 && lookups.len() < max_lookups;
            let skill_next = known_count > 0 && run.skills.can_offer_tool();
            match Self::make_request(&run, &extra, dev_next, skill_next) {
                Ok(next) => {
                    run.record.note_tools(&next);
                    current = next;
                }
                Err(e) => {
                    error = Some(e);
                    final_reason = FinishReason::Failed;
                    break;
                }
            }
            if !content.is_empty() && !content.ends_with('\n') {
                content.push_str("\n\n");
                sink(json!({ "type": "text_delta", "text": "\n\n" }));
            }
        }
        sink(
            serde_json::to_value(ChatEvent::TurnFinished {
                reason: final_reason,
                stats: final_stats,
            })
            .unwrap_or(Value::Null),
        );
        run.record.total_ms = millis(started);
        run.record.extra = extra;

        // As LOCAL: the last successful request's stats (they stay after a later stop or
        // failure); a stop keeps the partial text.
        let setup = run.setup;
        let details = setup.details;
        let skills = run.skills;
        let skill_cost = (skills.active() || !skills.records.is_empty())
            .then(|| JsonValue::Object(skills.cost()));
        let mut message = Message::assistant(AssistantReply {
            id: run.assistant_id,
            content,
            thinking,
            model: details.name.clone(),
            think: if details.thinking {
                JsonValue::Bool(setup.think)
            } else {
                JsonValue::Null
            },
            created_at: run.started_at,
            stopped,
            error,
            stats: last_good.as_ref().map(stats_object),
            context_limit: setup.context_limit,
            extra_stats: last_good
                .as_ref()
                .map(extra_stats_object)
                .unwrap_or_default(),
            developer: setup.developer,
            lookups,
            skills: skills.records.into_iter().map(JsonValue::Object).collect(),
            skill_cost,
        });
        message.set("request", JsonValue::from(run.record.to_value()));
        let to_save = message.clone();
        let saved = self.store.update(&run.chat_id, move |c| {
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
                let text = format!("Could not save the reply in chat {}: {e}", run.chat_id);
                eprintln!("{text}");
                if let Some(log) = &self.log {
                    log.error(&text);
                }
            }
        }
    }
}

/// Everything a running reply needs (LOCAL's `generate` locals).
struct TurnRun {
    chat_id: String,
    /// The conversation as sent (the model's copy).
    history: Vec<HistoryMessage>,
    system_prompt: String,
    /// The chat plus the system prompt without skills, for the skills budget.
    base_chars: usize,
    setup: Setup,
    skills: SkillSession,
    record: RequestRecord,
    started_at: String,
    assistant_id: String,
    /// The first request (built before `start`, so a refused one fails first).
    request: Value,
}

/// What `load_skill` answers when it was not offered in the request the model answered.
pub const SKILL_NOT_OFFERED: &str =
    "load_skill was not offered for this request (skill limit or budget reached, or skills off)";
/// How much of a lookup's output the reply keeps.
pub const LOOKUP_OUTPUT_MAX: usize = 20_000;

fn millis(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn record_json(o: &JsonObject) -> Value {
    JsonValue::Object(o.clone()).to_serde_json()
}

// ---- tool-call limits (security review 2026-12-09) ------------------------------------------

/// The most tool calls taken from one model response; the rest are dropped before anything is
/// recorded or run.
pub const MAX_TOOL_CALLS_PER_RESPONSE: usize = 10;
/// Extra calls one reply may make beyond its lookups and skill loads (unknown or refused names
/// included), before every further call is dropped.
const TOOL_CALL_SLACK: usize = 10;
/// The longest tool name kept (UTF-16 units).
const TOOL_NAME_MAX: usize = 64;
/// The largest tool-call arguments kept, as JSON text; bigger ones are replaced by a note.
const TOOL_ARGS_MAX_BYTES: usize = 8 * 1024;

/// How many tool calls one reply may make in all.
fn max_tool_calls_per_reply(max_lookups: usize) -> usize {
    max_lookups
        .saturating_add(MAX_LOADS_PER_REPLY)
        .saturating_add(TOOL_CALL_SLACK)
}

/// Caps one response's tool calls: at most [`MAX_TOOL_CALLS_PER_RESPONSE`], and no more than
/// are left of the reply's `max_total` (`used` counts the calls taken so far, unknown and
/// refused ones too). Names and arguments are cut to size. Returns how many were dropped.
pub(crate) fn limit_tool_calls(
    calls: &mut Vec<(String, Value)>,
    used: &mut usize,
    max_total: usize,
) -> usize {
    let left = max_total.saturating_sub(*used);
    let keep = calls.len().min(MAX_TOOL_CALLS_PER_RESPONSE).min(left);
    let dropped = calls.len() - keep;
    calls.truncate(keep);
    *used += keep;
    for (name, args) in calls.iter_mut() {
        if js_len(name) > TOOL_NAME_MAX {
            *name = js_slice(name, TOOL_NAME_MAX);
        }
        let size = match &*args {
            Value::String(s) => s.len(),
            other => serde_json::to_string(other).map_or(usize::MAX, |t| t.len()),
        };
        if size > TOOL_ARGS_MAX_BYTES {
            *args = json!({ "note": format!("arguments left out: {size} bytes, over the limit") });
        }
    }
    dropped
}

/// The request record's line for calls dropped by [`limit_tool_calls`].
fn dropped_calls_result(dropped: usize) -> Value {
    request_record::result_value(
        "(tool calls)",
        ("limit", "not run"),
        "not run",
        &format!("{dropped} more tool calls were dropped: over the limit for one reply"),
    )
}

/// The error when a reply's text and reasoning pass [`MAX_REPLY_BYTES`] across its requests.
fn reply_too_long() -> String {
    format!(
        "The reply was stopped: it passed {} MB of text, more than any real answer.",
        MAX_REPLY_BYTES / (1024 * 1024)
    )
}

/// A tool call's arguments: an object, or JSON text holding one (else `{}`), as LOCAL.
fn parse_arguments(args: Value) -> Value {
    match args {
        Value::Null => json!({}),
        Value::String(s) => serde_json::from_str(&s).unwrap_or_else(|_| json!({})),
        other => other,
    }
}

/// LOCAL's `charsOf` for the history sent.
fn chars_of_history(history: &[HistoryMessage]) -> usize {
    history.iter().map(|m| js_len(&m.content)).sum()
}

/// LOCAL's `charsOf` for this reply's tool messages.
fn chars_of_extra(extra: &[Value]) -> usize {
    extra
        .iter()
        .filter_map(|m| m.get("content").and_then(Value::as_str))
        .map(js_len)
        .sum()
}

/// What the lookups can do in Developer mode (LOCAL's `developerLines`).
pub fn developer_lines(folders: &[String], max_lookups: u64) -> String {
    let mut lines = vec![
        "You are in Developer mode. You can look at files on this PC, but only inside these folders:".to_owned(),
    ];
    lines.extend(folders.iter().map(|f| format!("- {f}")));
    lines.push("Tools (all read-only): list_folder, read_file, search_text, find_files. Use full paths from the folders above.".to_owned());
    lines.push("You cannot write, change, move or delete files, run commands or go online. Never claim you did.".to_owned());
    lines.push(format!(
        "You may make at most {max_lookups} lookups per reply, so choose them carefully. When you use a file, name its path."
    ));
    lines.join("\n")
}

/// The system prompt (LOCAL's `composeSystemPrompt`): Developer mode lines, then skills
/// (CORE.md, the list and skills loaded by `/name`), then the owner's own instructions, last,
/// so they win.
/// With skills off and chat mode it is exactly the owner's instructions.
pub fn compose_system_prompt(setup: &Setup, skill_block: &str) -> String {
    let mut parts = Vec::new();
    if setup.developer {
        parts.push(developer_lines(&setup.folders, setup.max_lookups));
    }
    if !skill_block.is_empty() {
        parts.push(skill_block.to_owned());
    }
    let own = setup.system_prompt.trim();
    if !own.is_empty() {
        parts.push(if skill_block.is_empty() {
            own.to_owned()
        } else {
            format!("## The user's own instructions (these win over any skill)\n{own}")
        });
    }
    parts.join("\n\n")
}

/// "Ask before each lookup" (Developer mode): the wait for Allow or Deny.
#[path = "chat_ask.rs"]
mod ask;
/// Pin, export, delete all, and a reply's request bodies for "What was sent".
#[path = "chat_extras.rs"]
mod extras;

#[cfg(test)]
#[path = "chat_service_tests.rs"]
mod tests;
