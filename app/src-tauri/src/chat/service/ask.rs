//! "Ask before each lookup" (Observatory's own, an optional Developer-mode switch, default off;
//! LOCAL has no such switch). With it on, each lookup the model asks for waits: the page gets
//! a `lookup` event with `status: "asking"` and shows Allow / Deny; `chat_lookup_answer`
//! resolves the wait. A denied lookup is never run and the model gets a refusal as the tool's
//! output, as LOCAL words refusals ("Refused: …").
//!
//! The wait ends on the first of: an answer, Stop (the turn's cancel token), a revocation
//! (the permission engine no longer allows the call; checked every second), or
//! [`ASK_TIMEOUT`] (then it counts as denied).
//!
//! Since S2b the card has scopes ([`Answer`]): Allow once, Allow for this chat (a session
//! approval in the permission engine, bound to the chat, capability, folders and tool) and
//! Always for this folder (a saved rule, only after a native confirmation; only when the call
//! touches exactly one folder). The asking event names the profile and the folders.
//!
//! H2: a change (a write tool) waits the same way, with the change itself (`change`: what kind,
//! which path, the diff) on the card. Its answers are Deny, Allow (this change) and, under "Ask
//! once per task", Allow changes for this reply ([`Answer::Task`]); a change is never allowed
//! "for this chat" or "always" from the card (the edit approval in Settings says that). A page reload loses the stream but not the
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
/// How often a waiting lookup checks that it is still permitted (re-reads the settings).
const RECHECK: Duration = Duration::from_secs(1);

/// The card's scope block: the profile, the capability, the folders, whether "Always for this
/// folder" can be offered (exactly one folder) and the rule that asked.
fn scope_json(scope: &AskScope) -> Value {
    let change = scope.capability == "write";
    let command = scope.capability == "execute";
    json!({
        "profile": scope.profile,
        "capability": scope.capability,
        "folders": scope.folders,
        "canAlways": scope.remote_origin.is_none() && !change && !command && !scope.once_only() && scope.folders.len() == 1,
        "canChat": scope.remote_origin.is_none() && !change && !command && !scope.once_only(),
        // H2: "Allow changes for this reply" only under "Ask once per task".
        "canTrustProject": command && scope.rule == "trustProject",
        "canTask": change && scope.rule == "askOnce",
        "kind": if scope.memory.is_some() { "memory" } else if scope.plugin.is_some() { "plugin" } else if change { "change" } else if command { "command" } else { "lookup" },
        "rule": scope.rule,
        "remoteOrigin": scope.remote_origin,
        // D20: which plug-in would run it, and the plug-in whose result came before this step.
        "plugin": scope.plugin,
        // H7: the note the model proposes, exactly as it would be saved.
        "memory": scope.memory,
        "outside": scope.outside.as_ref().map(|o| &o.name),
        "outsideHow": scope.outside.as_ref().map(|o| o.how.id()),
        "changedSince": scope.changed_since.map(crate::permissions::mode::RemoteChange::id),
    })
}

pub const DENIED: &str = "Refused: the user did not allow this lookup, so it was not run. Answer with what you have, or ask the user.";
pub const TIMED_OUT: &str = "Refused: nobody allowed this lookup within 5 minutes, so it was not run. Answer with what you have.";
pub const STOPPED: &str = "Refused: the reply was stopped while this lookup waited for the user.";

pub const REVOKED: &str = "Refused: permission for this lookup was withdrawn while it waited, so it was not run. Answer with what you have.";

/// H2: what the model is told when a change was not made, by why.
pub const CHANGE_DENIED: &str = "Refused: the user did not allow this change, so nothing was changed. Don't try it again; carry on without it or say what you would change.";
pub const CHANGE_TIMED_OUT: &str =
    "Refused: nobody allowed this change within 5 minutes, so nothing was changed.";
pub const CHANGE_STOPPED: &str =
    "Refused: the reply was stopped while this change waited for the user; nothing was changed.";
pub const CHANGE_REVOKED: &str = "Refused: permission to change files was withdrawn while this change waited, so nothing was changed.";

/// The words for the model when a change was not made (the lookup words, reworded).
pub fn change_refusal(output: &str) -> &'static str {
    match output {
        TIMED_OUT => CHANGE_TIMED_OUT,
        STOPPED => CHANGE_STOPPED,
        REVOKED => CHANGE_REVOKED,
        _ => CHANGE_DENIED,
    }
}

/// The owner's answer to a waiting lookup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Deny,
    /// Allow this call only.
    Once,
    /// Allow this tool in these folders for the rest of the session, in this chat.
    Chat,
    /// A saved "always" rule was confirmed natively for this tool and folder.
    Always,
    /// H2: allow this change and the rest of this reply's changes in these folders ("Ask once
    /// per task"). Held by the running reply only; nothing is saved.
    Task,
    TrustProject,
}

impl Answer {
    pub fn id(self) -> &'static str {
        match self {
            Self::Deny => "deny",
            Self::Once => "once",
            Self::Chat => "chat",
            Self::Always => "always",
            Self::Task => "task",
            Self::TrustProject => "trustProject",
        }
    }

    /// The page's `scope` (`once`, `chat`, `always`), with `allow: false` meaning Deny.
    pub fn from_page(allow: bool, scope: Option<&str>) -> Result<Self, String> {
        if !allow {
            return Ok(Self::Deny);
        }
        match scope.unwrap_or("once") {
            "once" => Ok(Self::Once),
            "chat" => Ok(Self::Chat),
            "always" => Ok(Self::Always),
            "task" => Ok(Self::Task),
            "trustProject" => Ok(Self::TrustProject),
            other => Err(format!("Unknown answer scope: {other}")),
        }
    }
}

/// Where a waiting lookup reaches: shown on the card, and what "for this chat" and "always"
/// are bound to.
#[derive(Clone, Debug, Default)]
pub struct AskScope {
    pub profile: String,
    pub capability: String,
    pub folders: Vec<String>,
    pub rule: String,
    pub remote_origin: Option<String>,
    /// Review step 4: another computer changed this project since you trusted it or saved an
    /// approval for it (the card says which, what a run can reach and what Undo cannot reverse).
    pub changed_since: Option<crate::permissions::mode::RemoteChange>,
    /// D20: the plug-in's tool this card is about (server, program, tool, kind).
    pub plugin: Option<Value>,
    /// D20: the plug-in whose result this reply has already read, when that is why it asks.
    pub outside: Option<crate::permissions::engine::Outside>,
    /// H7: the proposed note this card is about: its text, whose memory it is for, and what was
    /// read before it.
    pub memory: Option<Value>,
}

impl AskScope {
    /// D20 and H7: a plug-in's call and a proposed note are allowed one at a time.
    fn once_only(&self) -> bool {
        self.plugin.is_some() || self.memory.is_some()
    }
}

/// One lookup waiting for an answer.
pub struct PendingAsk {
    lookup_id: String,
    tool: String,
    args: Value,
    asked_at: String,
    scope: AskScope,
    /// H2: the change waiting for an answer (kind, path, diff), shown on the card.
    change: Option<Value>,
    answer: Sender<Answer>,
}

/// Waiting lookups by chat id (one turn per chat, so at most one each).
pub type Asks = Arc<Mutex<HashMap<String, PendingAsk>>>;

fn lock(asks: &Asks) -> MutexGuard<'_, HashMap<String, PendingAsk>> {
    asks.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Why a lookup was not run: the chip's summary and what the model is told.
#[derive(Debug)]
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

    /// Asks the page whether this lookup may run and waits. `Ok(answer)` = allowed with that
    /// scope. `still_allowed` is asked about once a second: when it says no (the profile or
    /// folders changed), the wait ends as a refusal.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ask_lookup(
        &self,
        chat_id: &str,
        lookup_id: &str,
        tool: &str,
        args: &Value,
        scope: &AskScope,
        change: Option<&Value>,
        cancel: &CancelToken,
        sink: &mut Sink,
        still_allowed: &dyn Fn() -> bool,
    ) -> Result<Answer, Refusal> {
        let (tx, rx) = mpsc::channel();
        let asked_at = now_iso();
        lock(&self.asks).insert(
            chat_id.to_owned(),
            PendingAsk {
                lookup_id: lookup_id.to_owned(),
                tool: tool.to_owned(),
                args: args.clone(),
                asked_at: asked_at.clone(),
                scope: scope.clone(),
                change: change.cloned(),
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
        asking.insert("scope", JsonValue::from(scope_json(scope)));
        if let Some(c) = change {
            asking.insert("change", JsonValue::from(c.clone()));
        }
        sink(json!({ "type": "lookup", "lookup": record_json(&asking) }));

        let deadline = Instant::now() + self.ask_timeout;
        let mut next_check = Instant::now() + RECHECK;
        let outcome = loop {
            if cancel.is_cancelled() {
                break Err(Refusal {
                    summary: "Stopped while waiting for your answer",
                    output: STOPPED,
                });
            }
            if Instant::now() >= next_check {
                next_check = Instant::now() + RECHECK;
                if !still_allowed() {
                    break Err(Refusal {
                        summary: "Not run: permission withdrawn while it waited",
                        output: REVOKED,
                    });
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break Err(Refusal {
                    summary: "Not run: no answer within 5 minutes",
                    output: TIMED_OUT,
                });
            }
            match rx.recv_timeout(left.min(POLL)) {
                Ok(Answer::Deny) | Err(RecvTimeoutError::Disconnected) => {
                    break Err(Refusal {
                        summary: "Not run: you chose Deny",
                        output: DENIED,
                    });
                }
                Ok(answer) => break Ok(answer),
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        let mut asks = lock(&self.asks);
        if asks.get(chat_id).is_some_and(|p| p.lookup_id == lookup_id) {
            asks.remove(chat_id);
        }
        outcome
    }

    /// The page's Allow (`true`) or Deny (`false`) for a waiting lookup, as Allow once.
    /// `false` when nothing with that id is waiting (already answered, timed out or stopped).
    #[cfg(test)]
    pub fn answer_lookup(
        &self,
        chat_id: &str,
        lookup_id: &str,
        allow: bool,
    ) -> Result<bool, String> {
        self.answer_lookup_scoped(chat_id, lookup_id, Answer::from_page(allow, None)?)
    }

    /// [`Self::answer_lookup`] with a scope. "Allow for this chat" records a session approval;
    /// "Always for this folder" first shows the native confirmation and saves the rule (an
    /// error, with the lookup still waiting, when it was not confirmed).
    pub fn answer_lookup_scoped(
        &self,
        chat_id: &str,
        lookup_id: &str,
        answer: Answer,
    ) -> Result<bool, String> {
        if !is_valid_chat_id(chat_id) {
            return Err("Invalid chat id".to_owned());
        }
        if !is_valid_message_id(lookup_id) {
            return Err("Invalid lookup id".to_owned());
        }
        let (tool, scope) = {
            let asks = lock(&self.asks);
            let Some(pending) = asks.get(chat_id).filter(|p| p.lookup_id == lookup_id) else {
                return Ok(false);
            };
            (pending.tool.clone(), pending.scope.clone())
        };
        // H2: a change is allowed once (or for this reply), never for the chat or always.
        let change = scope.capability == "write";
        match answer {
            // D20: a plug-in call is allowed once. Not asking is a setting, confirmed natively.
            // H7: every proposed note is approved by itself.
            Answer::Chat | Answer::Always | Answer::Task | Answer::TrustProject
                if scope.once_only() =>
            {
                return Err("Choose Allow once or Deny for this request.".to_owned());
            }
            Answer::Chat | Answer::Always
                if change || scope.capability == "execute" || scope.remote_origin.is_some() =>
            {
                return Err("Choose Allow once or Deny for this request.".to_owned());
            }
            Answer::TrustProject
                if scope.capability != "execute" || scope.rule != "trustProject" =>
            {
                return Err("Project trust was not requested for this call.".into());
            }
            Answer::Task if !change || scope.rule != "askOnce" => {
                return Err("That answer isn't offered here. Choose Allow or Deny.".to_owned());
            }
            _ => {}
        }
        match answer {
            Answer::Always => {
                let [folder] = scope.folders.as_slice() else {
                    return Err("“Always” works for a lookup in one folder. Choose Allow once or Allow for this chat.".to_owned());
                };
                // Outside the lock: the dialog waits for the owner.
                crate::permissions::service::save_always(
                    &self.permissions,
                    &self.settings,
                    &tool,
                    folder,
                )?;
            }
            Answer::Chat | Answer::Once | Answer::Deny | Answer::Task | Answer::TrustProject => {}
        }
        let mut asks = lock(&self.asks);
        let Some(pending) = asks.get(chat_id).filter(|p| p.lookup_id == lookup_id) else {
            return Ok(false);
        };
        let sent = pending.answer.send(answer).is_ok();
        // S15: only an answer that arrived allows more. The reply takes this lock before it goes
        // on, so the approval is there for its next lookup, and always before the reply ends: it
        // can't turn up after another branch cleared the approvals.
        if sent && answer == Answer::Chat {
            self.permissions.approve_for_chat(
                chat_id,
                crate::permissions::model::Capability::Read,
                &tool,
                &scope.folders,
            );
        }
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
                "scope": scope_json(&p.scope),
                "change": p.change,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use observatory_chats::{ChatStore, SettingsStore, new_chat_id, new_message_id};

    /// "Allow for this chat" counts only when the waiting lookup got the answer. One that ended
    /// meanwhile (stopped, timed out) leaves nothing allowed for the next branch.
    #[test]
    fn allow_for_this_chat_is_stored_only_when_the_answer_is_delivered() {
        let dir = TempDir::new();
        let svc = ChatService::new(
            ChatStore::open(&dir.0).unwrap(),
            Arc::new(SettingsStore::open(&dir.0).unwrap()),
            observatory_ollama::OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap(),
            observatory_ollama::StreamConfig::default(),
        );
        let (chat, lookup) = (new_chat_id(), new_message_id());
        let wait = || {
            let (answer, rx) = std::sync::mpsc::channel();
            lock(&svc.asks).insert(
                chat.clone(),
                PendingAsk {
                    lookup_id: lookup.clone(),
                    tool: "read_file".into(),
                    args: json!({}),
                    asked_at: String::new(),
                    scope: AskScope {
                        capability: "read".into(),
                        folders: vec!["C:/work".into()],
                        ..AskScope::default()
                    },
                    change: None,
                    answer,
                },
            );
            rx
        };
        drop(wait());
        assert_eq!(
            svc.answer_lookup_scoped(&chat, &lookup, Answer::Chat),
            Ok(false)
        );
        assert!(svc.permissions.approvals_for(&chat).is_empty());
        let rx = wait();
        assert_eq!(
            svc.answer_lookup_scoped(&chat, &lookup, Answer::Chat),
            Ok(true)
        );
        assert_eq!(rx.try_recv().unwrap(), Answer::Chat);
        assert_eq!(svc.permissions.approvals_for(&chat).len(), 1);
    }
}
