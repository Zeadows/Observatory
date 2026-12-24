//! Side chat: quick questions in a panel beside the main chat, ported from LOCAL's
//! `server/routes/side-chat.js`. Independent of Tauri so it can be tested against a fake
//! Ollama; [`crate::side_chat::bridge`] wraps it in commands.
//!
//! As in LOCAL, nothing here is ever written to disk and nothing is added to the main chat. The
//! page keeps the side conversation and sends the messages for the chosen computer. With a main chat
//! id ("Can see main chat"), a read-only copy of that chat goes in front as background: what
//! was said, with attached files named but never included, trimmed to the newest messages that
//! fit in about half the model's memory. Messages that were for another machine follow the
//! main chat's history choice for this destination (`chat::service::switch`). No tools, ever. The model, system prompt, thinking and
//! options are the main chat's (LOCAL's `resolveModel` with the default model).
//!
//! Differences from LOCAL, all deliberate:
//! - Skills are not offered in the side chat yet (Observatory's skills arrive in 2d-3).
//! - The stream is the main chat's (a `start` event, Ollama's turn events, then `done`), and a
//!   stopped or failed reply also ends with `done` (`stopped: true` or `error` set), as the
//!   main chat's `saved` does, instead of LOCAL's separate `error` line.
//! - One side reply at a time (the page has one side panel).
//! - Side replies are counted in memory for Settings > Usage ("since Observatory started"),
//!   because they are never saved and so never reach the stored statistics.

use crate::applog::Logger;
use crate::chat::service::{
    MAX_MESSAGE_CHARS, check_text, extra_stats_object, js_len, stats_object,
};
use crate::remote_ollama::{self, Destination};
use crate::settings::service::{Setup, embedding_only, resolve_setup};
use observatory_chats::{ChatStore, JsonValue, Settings, SettingsStore, is_valid_chat_id, now_iso};
use observatory_ollama::{
    CancelToken, ChatEvent, ChatRequestInput, ErrorKind, FinishReason, HistoryMessage,
    ModelDetails, OllamaClient, OllamaError, StreamConfig, TurnOutcome, grouped,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// LOCAL's `MAX_SIDE_MESSAGES`.
pub const MAX_SIDE_MESSAGES: usize = 60;
/// LOCAL's `CHARS_PER_TOKEN`: a rough English average, only used to size the copy.
const CHARS_PER_TOKEN: usize = 4;

pub const GAME_ACTIVE: &str = "Game mode is active. Try Side Chat again when it ends.";
const BUSY: &str = "A side reply is already being written. Stop it or wait for it to finish.";
const DESTINATION_CHANGED: &str =
    "The Side Chat destination changed. Check the new destination and send again.";
/// H11: the connection or the main chat's history choice changed before a retry.
const CHANGED_BEFORE_RETRY: &str = "The Side Chat destination or what it may see of the main chat changed, so nothing more was sent. Send again to use the current settings.";
pub const INTRO_ALONE: &str =
    "This is a side chat for quick questions. Keep answers short and to the point.";
pub const INTRO_WITH_MAIN: &str = "This is a side chat for quick questions. The messages before the line \"--- side chat starts ---\" are a read-only copy of the user's main conversation, given as background. Answer the side questions after it.";
pub const DIVIDER: &str = "--- side chat starts ---";

/// Receives the side turn's events (`start`, Ollama's turn events, `done`), in order.
pub type Sink = Box<dyn FnMut(Value) + Send>;

/// The exact model and machine shown before a side question is sent.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideDestination {
    model: String,
    origin: String,
    remote: bool,
    /// H7: the connection to another computer (its `address_id`). Turning the connection off
    /// and on, or replacing the address, changes it, so the panel keys its remembered sharing
    /// and messages by it, not by the address alone.
    #[serde(default)]
    connection: Option<String>,
}

#[derive(Serialize)]
pub struct SideDestinationStatus {
    destination: SideDestination,
    error: Option<String>,
}

/// Side replies since the app started, per model (never saved).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SideTally {
    pub replies: u64,
    pub prompt_tokens: u64,
    pub output_tokens: u64,
    pub eval_ms: u64,
}

pub struct SideChatService {
    pub(crate) game: std::sync::OnceLock<Arc<crate::game_mode::GameMode>>,
    chats: ChatStore,
    settings: Arc<SettingsStore>,
    /// D21: the side chat talks to the model only through the provider, like the main chat.
    client: OllamaClient,
    config: StreamConfig,
    running: Mutex<Option<CancelToken>>,
    tally: Mutex<BTreeMap<String, SideTally>>,
    started_at: String,
    log: Option<Arc<Logger>>,
}

fn relock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One side message as the page sends it.
struct SideMessage {
    role: &'static str,
    content: String,
}

/// LOCAL's `sideMessages`: 1 to 60 `{ role, content }`, the last one a question.
fn side_messages(value: &Value) -> Result<Vec<SideMessage>, String> {
    let list = value
        .as_array()
        .filter(|l| !l.is_empty() && l.len() <= MAX_SIDE_MESSAGES)
        .ok_or_else(|| format!("messages must be a list of 1 to {MAX_SIDE_MESSAGES}"))?;
    let mut out = Vec::with_capacity(list.len());
    for m in list {
        let role = match m.get("role").and_then(Value::as_str) {
            Some("user") => "user",
            Some("assistant") => "assistant",
            _ => return Err("Each message needs role user or assistant".to_owned()),
        };
        let fields = m.as_object().expect("has a role, so it is an object");
        if let Some(key) = fields
            .keys()
            .find(|k| !["role", "content"].contains(&k.as_str()))
        {
            return Err(format!("Unknown field: {key}"));
        }
        let Some(Value::String(content)) = fields.get("content").cloned() else {
            return Err("Message must be text".to_owned());
        };
        check_text(&content, "Message", MAX_MESSAGE_CHARS, role == "assistant")?;
        out.push(SideMessage { role, content });
    }
    if out.last().map(|m| m.role) != Some("user") {
        return Err("The last message must be your question".to_owned());
    }
    Ok(out)
}

/// Whether the copy of the main chat has this message. A stopped or failed reply has no text and
/// is left out, one from a workflow too.
fn in_copy(m: &observatory_chats::Message) -> bool {
    m.role() == "user" || m.role() == "assistant" && !m.content().is_empty()
}

/// LOCAL's `mainChatCopy`: what was said, with attached files named but not included. The
/// first `skip` messages are left out (the chat's history choice for this destination).
fn main_chat_copy(chat: &observatory_chats::Chat, skip: usize) -> Vec<HistoryMessage> {
    let mut out = Vec::new();
    for m in chat.messages().iter().skip(skip).filter(|m| in_copy(m)) {
        let role = m.role();
        let mut content =
            crate::chat::service::workflow_text(m).unwrap_or_else(|| m.content().to_owned());
        if role == "user" && !m.attachments().is_empty() {
            let names: Vec<String> = m
                .attachments()
                .iter()
                .map(|a| {
                    let field = |k: &str| a.as_object().and_then(|o| o.get(k)).cloned();
                    let name = field("name")
                        .and_then(|v| v.as_str().map(str::to_owned))
                        .unwrap_or_else(|| "file".to_owned());
                    let kind = field("kind")
                        .and_then(|v| v.as_str().map(str::to_owned))
                        .unwrap_or_default();
                    if kind == "pdf" {
                        let pages = field("pages")
                            .and_then(|v| v.as_u64())
                            .map_or_else(|| "?".to_owned(), |p| p.to_string());
                        format!("{name} (PDF, {pages} pages)")
                    } else {
                        format!("{name} ({kind})")
                    }
                })
                .collect();
            let names = names.join(", ");
            content = if content.is_empty() {
                format!("[Attached: {names}. Their contents are not included here.]")
            } else {
                format!("[Attached: {names}. Their contents are not included here.]\n{content}")
            };
        }
        out.push(HistoryMessage {
            role: role.to_owned(),
            content,
            images: Vec::new(),
        });
    }
    out
}

/// The ids of the messages [`main_chat_copy`] keeps, in the same order.
fn main_chat_ids(chat: &observatory_chats::Chat, skip: usize) -> Vec<String> {
    chat.messages()
        .iter()
        .skip(skip)
        .filter(|m| in_copy(m))
        .map(|m| m.id().to_owned())
        .collect()
}

/// H11: what one side request copied from the main chat, so each attempt can check that it
/// may still go (the history choice can change during a retry's wait).
struct MainCopy {
    chat_id: String,
    ids: Vec<String>,
}

/// LOCAL's trim: the newest messages of `all` that fit in about half the model's memory, minus
/// what the side chat itself uses. Stops at the first (from the newest) that does not fit.
/// A side question that Ollama refused because it did not fit (nothing was cut).
pub fn side_overflow_text(server: bool, needed: Option<u64>, available: Option<u64>) -> String {
    let sizes = match (needed, available) {
        (Some(n), Some(a)) => format!(
            " It needs about {} tokens and the model has room for {}.",
            grouped(n),
            grouped(a)
        ),
        (None, Some(a)) => format!(" The model has room for {} tokens.", grouped(a)),
        _ => String::new(),
    };
    let (who, more) = if server {
        (
            "your server",
            "starting the server with a larger context also helps",
        )
    } else {
        ("Ollama", "Settings › Model can give the model more context")
    };
    format!(
        "This side question doesn't fit the model's memory.{sizes} Nothing was cut: {who} \
         refused it. Ask something shorter, clear the side chat, or turn off “Can see main \
         chat”; {more}."
    )
}

fn fit_background(all: Vec<HistoryMessage>, limit: u64, side_chars: usize) -> Vec<HistoryMessage> {
    let half = (limit as usize) / 2;
    let mut budget = (half * CHARS_PER_TOKEN).saturating_sub(side_chars);
    let mut kept = Vec::new();
    for m in all.into_iter().rev() {
        let n = js_len(&m.content);
        if n > budget {
            break;
        }
        budget -= n;
        kept.push(m);
    }
    kept.reverse();
    kept
}

impl SideChatService {
    /// Reads main chats from `<data_dir>/chats` (never writes there).
    pub fn new(
        data_dir: &Path,
        settings: Arc<SettingsStore>,
        client: OllamaClient,
        config: StreamConfig,
    ) -> Result<Self, String> {
        Ok(Self {
            game: std::sync::OnceLock::new(),
            chats: ChatStore::open(data_dir).map_err(|e| e.to_string())?,
            settings,
            client,
            config,
            running: Mutex::new(None),
            tally: Mutex::default(),
            started_at: now_iso(),
            log: None,
        })
    }

    /// Logs every side turn (model, how it ended, counts; never any text).
    pub fn with_logger(mut self, log: Arc<Logger>) -> Self {
        self.log = Some(log);
        self
    }

    /// When counting began, and the side replies per model since then.
    pub fn tally(&self) -> (String, BTreeMap<String, SideTally>) {
        (self.started_at.clone(), relock(&self.tally).clone())
    }

    /// Whether a side reply is being written.
    pub fn is_busy(&self) -> bool {
        relock(&self.running).is_some()
    }

    /// Stops the side reply. `true` if one was running.
    pub fn stop(&self) -> bool {
        match relock(&self.running).as_ref() {
            Some(cancel) => {
                cancel.cancel();
                true
            }
            None => false,
        }
    }

    fn resolve(&self) -> Result<(Settings, SideDestination, Destination), String> {
        let settings = self.settings.get().map_err(|e| e.to_string())?;
        let (model, destination) =
            remote_ollama::resolve_model(&self.settings, &settings, &self.client, "")?;
        let shown = SideDestination {
            model,
            origin: destination.origin.clone(),
            remote: destination.remote,
            connection: destination.address_id.clone(),
        };
        Ok((settings, shown, destination))
    }

    fn chat_details(destination: &Destination, model: &str) -> Result<ModelDetails, String> {
        let mut details = destination.details(model)?;
        if embedding_only(&details.capabilities) {
            return Err("Choose a default chat model in Settings.".to_owned());
        }
        details.name = model.to_owned();
        Ok(details)
    }

    /// Gives the composer the route even when the selected model cannot answer.
    pub fn destination(&self) -> Result<SideDestinationStatus, String> {
        let (_, shown, destination) = self.resolve()?;
        let error = Self::chat_details(&destination, &shown.model).err();
        Ok(SideDestinationStatus {
            destination: shown,
            error,
        })
    }

    /// Checks the question, builds the request and starts the reply on its own thread. Returns
    /// the `start` event once it has been sent.
    pub fn send(
        self: &Arc<Self>,
        messages: &Value,
        main_chat_id: Option<&str>,
        shown: &SideDestination,
        mut sink: Sink,
    ) -> Result<Value, String> {
        if self.game_active() {
            return Err(GAME_ACTIVE.to_owned());
        }
        let side = side_messages(messages)?;
        let (settings, current, destination) = self.resolve()?;
        if &current != shown {
            return Err(DESTINATION_CHANGED.to_owned());
        }
        let details = Self::chat_details(&destination, &current.model)?;
        let mut setup = resolve_setup(&settings, details);
        setup.destination = Some(destination);
        // S5: the same effective context as the main chat (num_ctx, the model's own, what is
        // loaded, else Ollama's 4096; never the trained length). LOCAL assumed 8192 when the
        // model set nothing, which could be twice what Ollama really gives it.
        let provider = setup.destination().provider();
        let mut wire_details = setup.details.clone();
        wire_details.name = setup.wire_model().to_owned();
        let limit = provider
            .context_limits(&wire_details, &setup.options)
            .effective;
        let mut background = Vec::new();
        let mut copied = None;
        let mut main_total = 0;
        let mut left_out = 0;
        let mut choose = None;
        if let Some(id) = main_chat_id {
            if !is_valid_chat_id(id) {
                return Err("Invalid chat id".to_owned());
            }
            let main = self
                .chats
                .get(id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "Main chat not found".to_owned())?;
            // Review step 1: the main chat's history choice holds here too. Messages that were
            // for another machine go only if you chose to send them to this one; with no choice
            // yet they are left out and the panel offers the choice.
            let (skip, ask) =
                crate::chat::service::switch::left_out(&main, main.messages(), setup.destination());
            main_total = main_chat_copy(&main, 0).len();
            let all = main_chat_copy(&main, skip);
            left_out = main_total.saturating_sub(all.len());
            choose = ask;
            let side_chars = side.iter().map(|m| js_len(&m.content)).sum();
            background = fit_background(all, limit, side_chars);
            let ids = main_chat_ids(&main, skip);
            copied = Some(MainCopy {
                chat_id: id.to_owned(),
                ids: ids[ids.len().saturating_sub(background.len())..].to_vec(),
            });
        }
        let saw_main = main_chat_id.map(|_| {
            let mut saw = json!({
                "included": background.len(),
                "total": main_total,
                "leftOut": left_out,
                "choose": choose,
            });
            // The connection a choice would be for, so a choice made after it changed is
            // refused (see `switch::choose_history_for`).
            if choose.is_some() {
                saw["chooseAddress"] = json!(setup.destination().address_id);
            }
            saw
        });
        let intro = if background.is_empty() {
            INTRO_ALONE
        } else {
            INTRO_WITH_MAIN
        };
        let mut history = Vec::new();
        if !background.is_empty() {
            history.extend(background);
            history.push(HistoryMessage {
                role: "user".to_owned(),
                content: DIVIDER.to_owned(),
                images: Vec::new(),
            });
            history.push(HistoryMessage {
                role: "assistant".to_owned(),
                content: "Understood.".to_owned(),
                images: Vec::new(),
            });
        }
        history.extend(side.into_iter().map(|m| HistoryMessage {
            role: m.role.to_owned(),
            content: m.content,
            images: Vec::new(),
        }));
        // LOCAL's composeSystemPrompt in chat mode: the owner's instructions, then the intro.
        let system_prompt = [setup.system_prompt.as_str(), intro]
            .iter()
            .filter(|p| !p.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join("\n\n");
        let request = provider.build_request(&ChatRequestInput {
            model: setup.wire_model().to_owned(),
            history,
            system_prompt: Some(system_prompt),
            think: setup.think,
            supports_thinking: setup.details.thinking,
            options: setup.options.clone(),
            ..ChatRequestInput::default()
        });

        let cancel = {
            let mut running = relock(&self.running);
            if running.is_some() {
                return Err(BUSY.to_owned());
            }
            let cancel = CancelToken::new();
            *running = Some(cancel.clone());
            cancel
        };
        let start = json!({
            "type": "start",
            "model": setup.details.name,
            "destination": setup.destination().origin,
            "sawMainChat": saw_main,
        });
        sink(start.clone());
        let service = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("side-chat-turn".to_owned())
            .spawn(move || {
                service.run(&request, setup, copied, limit, &cancel, saw_main, sink);
            });
        if let Err(e) = spawned {
            *relock(&self.running) = None;
            return Err(format!("Could not start the reply: {e}"));
        }
        Ok(start)
    }

    fn game_active(&self) -> bool {
        self.game.get().is_some_and(|game| game.status().active())
    }

    /// H11: checked before each attempt, after any retry's wait: the destination is still the
    /// connection Settings names, and every main-chat message in the copy may still go to it.
    fn still_allowed(&self, setup: &Setup, copied: Option<&MainCopy>) -> bool {
        let Ok(settings) = self.settings.get() else {
            return false;
        };
        let destination = setup.destination();
        if !destination.still_current(&self.settings, &settings) {
            return false;
        }
        let Some(copied) = copied.filter(|c| !c.ids.is_empty()) else {
            return true;
        };
        let Ok(Some(main)) = self.chats.get(&copied.chat_id) else {
            return false;
        };
        let (skip, _) = crate::chat::service::switch::left_out(&main, main.messages(), destination);
        let allowed = main_chat_ids(&main, skip);
        copied.ids.iter().all(|id| allowed.contains(id))
    }

    #[allow(clippy::too_many_arguments)]
    fn run(
        &self,
        request: &Value,
        setup: Setup,
        copied: Option<MainCopy>,
        limit: u64,
        cancel: &CancelToken,
        saw_main: Option<Value>,
        mut sink: Sink,
    ) {
        let mut content = String::new();
        let mut thinking = String::new();
        let inference = self.game.get().map(|game| game.inference());
        let outcome = if self.game_active() {
            TurnOutcome {
                sent_attempts: Vec::new(),
                attempted: false,
                answered_attempts: Vec::new(),
                streamed: false,
                reason: FinishReason::Failed,
                stats: Default::default(),
                error: Some(OllamaError::new(ErrorKind::Protocol, GAME_ACTIVE)),
                retries: Vec::new(),
            }
        } else {
            let provider = setup.destination().provider();
            let _serving = self
                .game
                .get()
                .filter(|_| setup.destination().is_server_here())
                .map(|game| game.serving());
            provider.chat_stream_attempts(
                cancel,
                &self.config,
                &mut || {
                    if !self.still_allowed(&setup, copied.as_ref()) {
                        return Err(OllamaError::new(
                            ErrorKind::RequestRefused,
                            CHANGED_BEFORE_RETRY,
                        ));
                    }
                    Ok(provider.wire_bytes(request))
                },
                &mut |event| {
                    match &event {
                        ChatEvent::TextDelta { text } => content.push_str(text),
                        ChatEvent::ReasoningDelta { text } => thinking.push_str(text),
                        _ => {}
                    }
                    sink(serde_json::to_value(&event).unwrap_or(Value::Null));
                },
            )
        };
        drop(inference);
        let model = setup.details.name.clone();
        let s = &outcome.stats;
        if let Some(log) = &self.log {
            let n = |v: Option<u64>| v.map_or_else(|| "-".to_owned(), |v| v.to_string());
            log.info(
                "side",
                "chat turn",
                &[
                    ("model", model.as_str().into()),
                    ("finish", format!("{:?}", outcome.reason).into()),
                    ("saw_main_chat", saw_main.is_some().into()),
                    ("total_ms", n(s.total_ms).into()),
                    ("prompt_tokens", n(s.prompt_tokens).into()),
                    ("output_tokens", n(s.output_tokens).into()),
                ],
            );
        }
        let (stopped, error, stats) = match outcome.reason {
            FinishReason::Completed | FinishReason::MaxTokens => {
                let mut o = stats_object(s);
                o.insert("contextLimit", limit);
                for (k, v) in extra_stats_object(s).iter() {
                    o.insert(k, v.clone());
                }
                let mut tally = relock(&self.tally);
                let t = tally.entry(model.clone()).or_default();
                t.replies += 1;
                t.prompt_tokens = t.prompt_tokens.saturating_add(s.prompt_tokens.unwrap_or(0));
                t.output_tokens = t.output_tokens.saturating_add(s.output_tokens.unwrap_or(0));
                t.eval_ms = t.eval_ms.saturating_add(s.eval_ms.unwrap_or(0));
                (false, None, JsonValue::Object(o).to_serde_json())
            }
            FinishReason::Cancelled => (true, None, Value::Null),
            FinishReason::Failed => (
                false,
                Some(
                    outcome
                        .error
                        .as_ref()
                        .map(|e| match e.kind {
                            // The chat's wording offers summaries and a new chat, which the
                            // side chat does not have.
                            ErrorKind::ContextOverflow { needed, available } => side_overflow_text(
                                setup.destination().is_server(),
                                needed,
                                available,
                            ),
                            _ => e.message.clone(),
                        })
                        .filter(|m| !m.is_empty())
                        .unwrap_or_else(|| "Something went wrong".to_owned()),
                ),
                Value::Null,
            ),
        };
        // Free for the next question before the page hears the reply is done.
        *relock(&self.running) = None;
        sink(json!({
            "type": "done",
            "message": {
                "role": "assistant",
                "content": content,
                "thinking": thinking,
                "model": model,
                "stats": stats,
                "sawMainChat": saw_main,
                "stopped": stopped,
                "error": error,
            },
        }));
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
