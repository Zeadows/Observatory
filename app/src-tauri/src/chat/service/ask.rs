//! "Ask before each lookup" (Observatory's own, an optional Developer-mode switch, default off;
//! LOCAL has no such switch). With it on, each lookup the model asks for waits: the page gets
//! a `lookup` event with `status: "asking"` and shows Allow / Deny; `chat_lookup_answer`
//! resolves the wait. A denied lookup is never run and the model gets a refusal as the tool's
//! output, as LOCAL words refusals ("Refused: …").
//!
//! The wait ends on the first of: an answer, Stop (the turn's cancel token), or
//! [`ASK_TIMEOUT`] (then it counts as denied). A page reload loses the stream but not the
//! wait: `chat_get` reports the waiting lookup under `asking`, so the reopened chat can show
//! the card again and answer it.

use super::turn::record_json;
use super::{ChatService, Sink};
use observatory_chats::{JsonObject, JsonValue, is_valid_chat_id, is_valid_message_id, now_iso};
use observatory_ollama::CancelToken;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a lookup waits for Allow or Deny before it counts as denied.
pub const ASK_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// How often a waiting lookup checks for Stop.
const POLL: Duration = Duration::from_millis(100);

pub const DENIED: &str = "Refused: the user did not allow this lookup, so it was not run. Answer with what you have, or ask the user.";
pub const TIMED_OUT: &str = "Refused: nobody allowed this lookup within 5 minutes, so it was not run. Answer with what you have.";
pub const STOPPED: &str = "Refused: the reply was stopped while this lookup waited for the user.";

/// One lookup waiting for an answer.
pub struct PendingAsk {
    lookup_id: String,
    tool: String,
    args: Value,
    asked_at: String,
    answer: Sender<bool>,
}

/// Waiting lookups by chat id (one turn per chat, so at most one each).
pub type Asks = Arc<Mutex<HashMap<String, PendingAsk>>>;

fn lock(asks: &Asks) -> MutexGuard<'_, HashMap<String, PendingAsk>> {
    asks.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Why a lookup was not run: the chip's summary and what the model is told.
pub struct Refusal {
    pub summary: &'static str,
    pub output: &'static str,
}

/// The lookup as stored on the reply and sent to the page, in LOCAL's key order.
pub fn refused_lookup(id: &str, tool: &str, args: &Value, refusal: &Refusal) -> JsonObject {
    let mut o = JsonObject::new();
    o.insert("id", id);
    o.insert("tool", tool);
    o.insert("args", JsonValue::from(args.clone()));
    o.insert("ok", false);
    o.insert("path", JsonValue::Null);
    o.insert("summary", refusal.summary);
    o.insert("output", refusal.output);
    o.insert("status", "done");
    o
}

impl ChatService {
    /// Shortens the wait (tests only).
    #[cfg(test)]
    pub fn with_ask_timeout(mut self, timeout: Duration) -> Self {
        self.ask_timeout = timeout;
        self
    }

    /// Asks the page whether this lookup may run and waits. `None` = allowed.
    pub(super) fn ask_lookup(
        &self,
        chat_id: &str,
        lookup_id: &str,
        tool: &str,
        args: &Value,
        cancel: &CancelToken,
        sink: &mut Sink,
    ) -> Option<Refusal> {
        let (tx, rx) = mpsc::channel();
        let asked_at = now_iso();
        lock(&self.asks).insert(
            chat_id.to_owned(),
            PendingAsk {
                lookup_id: lookup_id.to_owned(),
                tool: tool.to_owned(),
                args: args.clone(),
                asked_at: asked_at.clone(),
                answer: tx,
            },
        );
        let mut asking = JsonObject::new();
        asking.insert("id", lookup_id);
        asking.insert("tool", tool);
        asking.insert("args", JsonValue::from(args.clone()));
        asking.insert("status", "asking");
        asking.insert("askedAt", asked_at.as_str());
        asking.insert("timeoutSecs", self.ask_timeout.as_secs());
        sink(json!({ "type": "lookup", "lookup": record_json(&asking) }));

        let deadline = Instant::now() + self.ask_timeout;
        let outcome = loop {
            if cancel.is_cancelled() {
                break Some(Refusal {
                    summary: "Stopped while waiting for your answer",
                    output: STOPPED,
                });
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break Some(Refusal {
                    summary: "Not run: no answer within 5 minutes",
                    output: TIMED_OUT,
                });
            }
            match rx.recv_timeout(left.min(POLL)) {
                Ok(true) => break None,
                Ok(false) | Err(RecvTimeoutError::Disconnected) => {
                    break Some(Refusal {
                        summary: "Not run: you chose Deny",
                        output: DENIED,
                    });
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        let mut asks = lock(&self.asks);
        if asks.get(chat_id).is_some_and(|p| p.lookup_id == lookup_id) {
            asks.remove(chat_id);
        }
        outcome
    }

    /// The page's Allow (`true`) or Deny (`false`) for a waiting lookup. `false` when nothing
    /// with that id is waiting (already answered, timed out or stopped).
    pub fn answer_lookup(
        &self,
        chat_id: &str,
        lookup_id: &str,
        allow: bool,
    ) -> Result<bool, String> {
        if !is_valid_chat_id(chat_id) {
            return Err("Invalid chat id".to_owned());
        }
        if !is_valid_message_id(lookup_id) {
            return Err("Invalid lookup id".to_owned());
        }
        let mut asks = lock(&self.asks);
        let Some(pending) = asks.get(chat_id).filter(|p| p.lookup_id == lookup_id) else {
            return Ok(false);
        };
        let sent = pending.answer.send(allow).is_ok();
        asks.remove(chat_id);
        Ok(sent)
    }

    /// The lookup waiting in this chat, for `chat_get` (`null` when none).
    pub(super) fn asking(&self, chat_id: &str) -> Value {
        lock(&self.asks).get(chat_id).map_or(Value::Null, |p| {
            json!({
                "id": p.lookup_id,
                "tool": p.tool,
                "args": p.args,
                "status": "asking",
                "askedAt": p.asked_at,
                "timeoutSecs": self.ask_timeout.as_secs(),
            })
        })
    }
}
