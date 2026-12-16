//! Review step 1 (H1/H2): an existing chat that moves to another computer does not take its
//! earlier messages there unless you say so.
//!
//! Each reply records the machine it was sent to (`request.destination`). A question belongs
//! to the machine that answered it. When the next request goes to another computer and the
//! chat holds messages that belong to a different machine (this PC or a third computer),
//! nothing is sent until a choice for this chat and that computer is saved on the chat
//! (`historyChoices`): send the history too, or start fresh, which leaves out every message
//! up to the switch. A choice lasts while that address stays connected: turning the
//! connection off forgets it, like the address's approval and workspace grants. Side Chat's
//! copy of the chat and "Summarise older messages…" obey the same choice. Earlier tool results, file contents and folder paths live in those
//! messages, so this is checked where the request is built, not only in the page. Moving back
//! to this PC needs no choice.

use super::*;
use crate::chat::context::Active;
use crate::remote_ollama::Destination;
use observatory_chats::now_iso;
use observatory_ollama::HistoryMessage;

/// The chat key holding `{ origin: { choice, through } }`.
pub const KEY: &str = "historyChoices";
/// The role given to a withheld message in the model's copy: `build_chat_request` sends only
/// user and assistant turns, and "What was sent" lists it as not sent.
pub const WITHHELD: &str = "withheld";
/// Ends the refusal text, so the page can offer the choice: `(historyChoice <message id>)`.
const MARK: &str = "historyChoice";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Send the earlier messages to this computer too.
    Include,
    /// Leave out every message up to the switch.
    Fresh,
}

impl Choice {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "include" => Ok(Self::Include),
            "fresh" => Ok(Self::Fresh),
            _ => Err("Choose include or fresh.".into()),
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Include => "include",
            Self::Fresh => "fresh",
        }
    }
}

/// What the next request to a destination may contain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Nothing from another machine, or this PC is the recipient.
    All,
    /// You chose to send the earlier messages: they go, and the record says so.
    Included { through: String },
    /// You chose to start fresh: the first `count` messages are left out.
    Withhold { count: usize, through: String },
    /// No choice yet for the messages up to `through`: nothing may be sent.
    Ask { through: String },
}

fn destination_of(message: &Message) -> Option<&str> {
    message
        .get("request")
        .and_then(JsonValue::as_object)
        .and_then(|request| request.get("destination"))
        .and_then(JsonValue::as_str)
}

/// The machine each message belongs to: a reply's recorded destination (none for replies
/// saved before destinations were recorded), and for a question the reply that answered it.
/// `None` marks a message no request has answered yet (the one being sent) or a non-chat role.
fn owners(messages: &[Message]) -> Vec<Option<Option<&str>>> {
    let mut out = vec![None; messages.len()];
    let mut answered_by: Option<Option<&str>> = None;
    for (i, message) in messages.iter().enumerate().rev() {
        out[i] = match message.role() {
            "assistant" => {
                answered_by = Some(destination_of(message));
                answered_by
            }
            "user" => answered_by,
            _ => None,
        };
    }
    out
}

/// The last message that belongs to a machine other than `origin`.
fn last_foreign(messages: &[Message], origin: &str) -> Option<usize> {
    owners(messages)
        .iter()
        .rposition(|owner| owner.is_some_and(|machine| machine != Some(origin)))
}

/// The saved choice for this address, only while its connection lasts: turning the connection
/// off (or replacing the address) gives it a new `address_id`, so an address that is later
/// given to another machine on the home network does not inherit "include".
fn saved(chat: &Chat, destination: &Destination) -> Option<(Choice, String)> {
    let entry = chat
        .get(KEY)?
        .as_object()?
        .get(destination.origin.as_str())?
        .as_object()?;
    let address = entry.get("address").and_then(JsonValue::as_str);
    if address != destination.address_id.as_deref() {
        return None;
    }
    let choice = Choice::parse(entry.get("choice")?.as_str()?).ok()?;
    let through = entry.get("through")?.as_str()?.to_owned();
    Some((choice, through))
}

/// The plan for a request to `destination` whose conversation is `messages` (the chat's
/// messages as they will be sent, without the reply being written).
pub fn plan(chat: &Chat, messages: &[Message], destination: &Destination) -> Plan {
    if !destination.remote {
        return Plan::All;
    }
    let origin = destination.origin.as_str();
    let Some(last) = last_foreign(messages, origin) else {
        return Plan::All;
    };
    let covered = saved(chat, destination).and_then(|(choice, through)| {
        let at = messages.iter().position(|m| m.id() == through)?;
        (at >= last).then_some((choice, through, at))
    });
    match covered {
        Some((Choice::Include, through, _)) => Plan::Included { through },
        Some((Choice::Fresh, through, at)) => Plan::Withhold {
            count: at + 1,
            through,
        },
        None => Plan::Ask {
            through: messages[last].id().to_owned(),
        },
    }
}

/// The refusal while no choice is saved. Plain words first; the page reads the mark at the end.
pub fn refusal(destination: &Destination, through: &str) -> String {
    format!(
        "This chat's earlier messages were for another computer. Choose whether to send them to {} before this reply. ({MARK} {through})",
        destination.origin
    )
}

/// How many of `messages` (from the start) may not go to `destination`, and whether that is
/// because no choice is saved yet (`Some(through)`). For copies of a chat that go elsewhere:
/// Side Chat's background and a summary's transcript.
pub fn left_out(
    chat: &Chat,
    messages: &[Message],
    destination: &Destination,
) -> (usize, Option<String>) {
    match plan(chat, messages, destination) {
        Plan::All | Plan::Included { .. } => (0, None),
        Plan::Withhold { count, .. } => (count, None),
        Plan::Ask { through } => {
            let count = messages
                .iter()
                .position(|m| m.id() == through)
                .map_or(messages.len(), |at| at + 1);
            (count, Some(through))
        }
    }
}

/// Fails with [`refusal`] when `messages` may not go to `destination` yet.
pub fn check(chat: &Chat, messages: &[Message], destination: &Destination) -> Result<(), String> {
    match plan(chat, messages, destination) {
        Plan::Ask { through } => Err(refusal(destination, &through)),
        _ => Ok(()),
    }
}

/// Leaves the first `count` messages out of the model's copy, with any summary that reaches
/// into them (its text was written from them). Returns how many messages were left out.
pub fn withhold(history: &mut [HistoryMessage], active: &mut Vec<Active>, count: usize) -> usize {
    let mut count = count.min(history.len());
    for summary in active.iter() {
        let span = summary.span();
        if span.first < count {
            count = count.max((span.last + 1).min(history.len()));
        }
    }
    active.retain(|summary| summary.span().first >= count);
    for message in history.iter_mut().take(count) {
        message.role = WITHHELD.to_owned();
        message.content.clear();
        message.images.clear();
    }
    count
}

/// The record's note for "What was sent".
pub fn record(plan: &Plan, destination: &Destination, withheld: usize) -> Option<Value> {
    let (choice, through) = match plan {
        Plan::Included { through } => (Choice::Include, through),
        Plan::Withhold { through, .. } => (Choice::Fresh, through),
        Plan::All | Plan::Ask { .. } => return None,
    };
    Some(json!({
        "choice": choice.id(),
        "through": through,
        "origin": destination.origin,
        "withheld": withheld,
    }))
}

impl ChatService {
    /// Saves your choice for this chat's earlier messages and the computer behind `model`.
    /// `through` is the message named by the refusal; it must still be in the chat and belong
    /// to another machine, so a choice is never stretched over messages you have not seen.
    pub fn choose_history(
        &self,
        chat_id: &str,
        model: &str,
        choice: &str,
        through: &str,
    ) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        if !is_valid_message_id(through) {
            return Err("Invalid message id".to_owned());
        }
        let choice = Choice::parse(choice)?;
        let settings = self.settings.get().map_err(store_error)?;
        let destination =
            remote_ollama::Destination::from_id(&self.settings, &settings, &self.client, model)?;
        if !destination.remote {
            return Err("This model runs on this PC, so there is nothing to choose.".into());
        }
        let origin = destination.origin.clone();
        let mut problem = None;
        self.store
            .update(chat_id, |chat| {
                if let Some(reason) = chat.read_only_reason() {
                    problem = Some(reason);
                    return false;
                }
                let owners = owners(chat.messages());
                let foreign = chat
                    .messages()
                    .iter()
                    .position(|m| m.id() == through)
                    .is_some_and(|at| owners[at].is_some_and(|m| m != Some(origin.as_str())));
                if !foreign {
                    problem = Some("This chat changed. Send your message again.".to_owned());
                    return false;
                }
                let mut all = chat
                    .get(KEY)
                    .map(JsonValue::to_serde_json)
                    .filter(Value::is_object)
                    .unwrap_or_else(|| json!({}));
                all[origin.as_str()] = json!({
                    "choice": choice.id(),
                    "through": through,
                    "address": destination.address_id,
                    "at": now_iso(),
                });
                chat.set(KEY, JsonValue::from(all));
                true
            })
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        if let Some(problem) = problem {
            return Err(problem);
        }
        Ok(json!({ "choice": choice.id(), "origin": origin }))
    }
}
