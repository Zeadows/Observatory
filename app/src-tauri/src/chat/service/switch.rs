//! Review step 1 (H1/H2): an existing chat that moves to another computer does not take its
//! earlier messages there unless you say so.
//!
//! Each reply records the machine it was sent to (`request.destination`). A question belongs
//! to the machine that answered it. When the next request goes to another computer and the
//! chat holds messages that belong to a different machine (this PC or a third computer),
//! nothing is sent until a choice for this chat and that computer is saved on the chat
//! (`historyChoices`): send the history too, or start fresh, which leaves out every message
//! up to the switch. A choice lasts while that address stays connected: turning the
//! connection off forgets it, like the address's approval and workspace grants, and "Ask next
//! time" (`forget`) forgets it for one chat and connection. Side Chat's
//! copy of the chat and "Summarise older messages…" obey the same choice. Earlier tool results, file contents and folder paths live in those
//! messages, so this is checked where the request is built, not only in the page. Moving back
//! to this PC needs no choice.
//!
//! S18a: a quick ask leaves earlier messages out as well, for another reason: each question
//! asked from the quick ask box starts fresh, although the day's questions share one chat. Its
//! message carries [`QUICK`], and a request on this PC starts at the last one ([`quick_start`]).

use super::*;
use crate::chat::context::{self, Active};
use crate::remote_ollama::Destination;
use observatory_chats::now_iso;
use observatory_ollama::HistoryMessage;

/// The chat key holding `{ origin: { choice, through } }`.
pub const KEY: &str = "historyChoices";
/// The role given to a withheld message in the model's copy: `build_chat_request` sends only
/// user and assistant turns, and "What was sent" lists it as not sent.
pub const WITHHELD: &str = "withheld";
/// [`WITHHELD`] for messages before the last quick ask (S18a).
pub const WITHHELD_QUICK: &str = "withheld-quick";
/// The user-message key (`true`) of a question that starts fresh: one asked from the quick ask
/// box that is not a follow-up there.
pub const QUICK: &str = "quickAsk";
/// The `historyChoice.choice` recorded when messages before a quick ask were left out.
pub const QUICK_CHOICE: &str = "quick";
/// Ends the refusal text, so the page can offer the choice:
/// `(historyChoice <message id> <connection id>)`. The answer names that connection, so a
/// choice made while the connection changed is refused, not saved for the new one.
const MARK: &str = "historyChoice";

/// Refused before anything is saved when the other computer's connection has no lasting id:
/// with none, no choice or recipient can be kept for it.
fn no_record(destination: &Destination) -> String {
    format!(
        "I could not record this connection, so nothing was saved or sent. Turn {} off and on again in Settings › Model.",
        destination.setting()
    )
}

/// M7: the plan an approval names is not the chat's last reply.
pub const PLAN_GONE: &str = "This plan is no longer the latest reply. Ask for the plan again.";
/// F7: the plan is covered by a saved summary, so the model would see the summary instead.
pub const PLAN_SUMMARISED: &str = "This plan is inside a summary, so the model would not see it. Nothing was sent and the permission mode was not changed. Undo the summary, or ask for the plan again.";

/// The chat message key listing the computers you chose to send a question's files to again
/// (`[{ origin, address }]`), so a later Retry there doesn't ask again (H6).
pub const FILES_SENT_TO: &str = "filesSentTo";
/// The most computers one question remembers.
const MAX_FILES_SENT_TO: usize = 8;

/// A request to another computer needs the connection's lasting id before anything is
/// saved for it (a question's recipient, a history choice).
pub fn usable(destination: &Destination) -> Result<(), String> {
    if destination.remote && destination.address_id.is_none() {
        return Err(no_record(destination));
    }
    Ok(())
}

/// The ` <connection id>` part of a mark, empty when the connection has none.
fn mark_address(destination: &Destination) -> String {
    destination
        .address_id
        .as_deref()
        .map(|address| format!(" {address}"))
        .unwrap_or_default()
}

/// An answer from a dialog must be for the connection the dialog was about (`shown`, from the
/// refusal's mark). If it was turned off and on, or replaced, while the dialog was open, the
/// answer is refused and you are asked again on the next try.
fn same_connection(destination: &Destination, shown: Option<&str>) -> Result<(), String> {
    if shown.is_some() && shown == destination.address_id.as_deref() {
        return Ok(());
    }
    Err(format!(
        "The connection to {} changed while you were choosing, so nothing was saved or sent. Try again to answer for the new connection.",
        destination.origin
    ))
}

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
    /// This PC, and the conversation has a quick ask: the `count` messages before it are left out.
    QuickAsk { count: usize, through: String },
    /// No choice yet for the messages up to `through`: nothing may be sent.
    Ask { through: String },
}

/// The machine a message belongs to: an origin and the connection's `address_id` (see
/// `remote_ollama::Approval::address_id`). `origin: None` is a message whose machine is not
/// known (a reply saved before destinations were recorded, or a question nothing has
/// answered that was saved before questions recorded their recipient).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Machine<'a> {
    origin: Option<&'a str>,
    address: Option<&'a str>,
}

const UNKNOWN: Machine<'static> = Machine {
    origin: None,
    address: None,
};

impl Machine<'_> {
    /// H7: the same machine only when both the origin and the connection match. Turning the
    /// connection off and on, or replacing the address, gives a new connection, so earlier
    /// messages count as another machine's even at the same address.
    fn is(&self, destination: &Destination) -> bool {
        self.origin == Some(destination.origin.as_str())
            && self.address.is_some()
            && self.address == destination.address_id.as_deref()
    }
}

fn machine_of<'a>(
    fields: Option<&'a observatory_chats::JsonObject>,
    origin: &str,
    address: &str,
) -> Machine<'a> {
    let field = |key: &str| fields.and_then(|f| f.get(key)).and_then(JsonValue::as_str);
    match field(origin) {
        Some(found) => Machine {
            origin: Some(found),
            address: field(address),
        },
        None => UNKNOWN,
    }
}

/// The chat message key a question's intended recipient is saved under, when it is saved.
pub const RECIPIENT: &str = "recipient";

/// H5: the recipient a question is saved for (`{ origin, address }`), so a question that is
/// still waiting for its reply, or whose reply was never saved, still has an owner.
pub fn recipient(destination: &Destination) -> JsonValue {
    JsonValue::from(json!({
        "origin": destination.origin,
        "address": destination.address_id,
    }))
}

/// The machine each message belongs to: a reply's recorded destination, and for a question the
/// recipient it was saved for, else the reply that answered it. A question with neither is
/// unknown, which counts as another machine for a remote request (H5). `None` marks a
/// non-chat role.
fn owners(messages: &[Message]) -> Vec<Option<Machine<'_>>> {
    let mut out = vec![None; messages.len()];
    let mut answered_by: Option<Machine<'_>> = None;
    for (i, message) in messages.iter().enumerate().rev() {
        out[i] = match message.role() {
            "assistant" => {
                let request = message.get("request").and_then(JsonValue::as_object);
                answered_by = Some(machine_of(request, "destination", "destinationAddress"));
                answered_by
            }
            "user" => match message.get(RECIPIENT).and_then(JsonValue::as_object) {
                Some(fields) => Some(machine_of(Some(fields), "origin", "address")),
                None => Some(answered_by.unwrap_or(UNKNOWN)),
            },
            _ => None,
        };
    }
    out
}

/// The last message that belongs to a machine other than `destination`.
fn last_foreign(messages: &[Message], destination: &Destination) -> Option<usize> {
    owners(messages)
        .iter()
        .rposition(|owner| owner.is_some_and(|machine| !machine.is(destination)))
}

/// The saved choice for this address, only while its connection lasts: turning the connection
/// off (or replacing the address) gives it a new `address_id`, so an address that is later
/// given to another machine on the home network does not inherit "include". A connection with
/// no id yet (its record could not be updated) has no saved choice.
/// Also returns the summaries the choice was made with (none for a choice saved before
/// summaries were recorded).
fn saved(chat: &Chat, destination: &Destination) -> Option<(Choice, String, Vec<String>)> {
    let entry = chat
        .get(KEY)?
        .as_object()?
        .get(destination.origin.as_str())?
        .as_object()?;
    let address = entry.get("address").and_then(JsonValue::as_str);
    if address.is_none() || address != destination.address_id.as_deref() {
        return None;
    }
    let choice = Choice::parse(entry.get("choice")?.as_str()?).ok()?;
    let through = entry.get("through")?.as_str()?.to_owned();
    let summaries = match entry.get(SUMMARIES_CHOSEN) {
        Some(JsonValue::Array(ids)) => ids
            .iter()
            .filter_map(JsonValue::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    Some((choice, through, summaries))
}

/// F10: the `choice` that puts back the previous one.
const UNDO: &str = "undo";
/// The `choice` that reads what is saved for the connection in use now, changing nothing.
const SAVED: &str = "saved";
/// The `choice` that deletes the chat's saved choice (and its undo backup) for the connection in
/// use now, so the next request to that computer asks again. It only ever removes consent.
const FORGET: &str = "forget";
/// The choice key holding the choice it replaced.
const PREVIOUS: &str = "previous";

/// The choice key listing the summaries a choice was made with.
const SUMMARIES_CHOSEN: &str = "summaries";

/// Summary provenance (final review 2026-12-17): a saved summary is text written or edited on
/// this PC, so it counts as this PC's even when it replaces the other computer's own messages.
/// It goes to `destination` only under a choice made after it was saved. Returns the last
/// message a summary that no choice covers stands in for. A summary that "Start fresh" leaves
/// out anyway is not counted.
///
/// `active` is about the whole conversation shown, and `messages` may be only its start (Edit and
/// Try again, S15). A summary reaching past `messages` is not sent with them: the branch about
/// to start doesn't show all it covers. So it is ignored, never cut to fit.
fn unchosen_summary(
    active: &[Active],
    saved: Option<&(Choice, String, Vec<String>)>,
    messages: &[Message],
) -> Option<usize> {
    let withheld = match saved {
        Some((Choice::Fresh, through, _)) => messages
            .iter()
            .position(|m| m.id() == through)
            .map_or(0, |at| at + 1),
        _ => 0,
    };
    active
        .iter()
        .filter(|a| a.last < messages.len())
        .filter(|a| a.first >= withheld)
        .filter(|a| saved.is_none_or(|(_, _, ids)| !ids.contains(&a.summary.id)))
        .map(|a| a.last)
        .max()
}

/// Where the conversation a request on this PC carries starts: the last quick ask, else 0.
pub fn quick_start(messages: &[Message]) -> usize {
    messages
        .iter()
        .rposition(|m| {
            m.role() == "user" && m.get(QUICK).and_then(JsonValue::as_bool) == Some(true)
        })
        .unwrap_or(0)
}

/// The plan for a request to `destination` whose conversation is `messages` (the chat's
/// messages as they will be sent, without the reply being written).
pub fn plan(chat: &Chat, messages: &[Message], destination: &Destination) -> Plan {
    if !destination.remote {
        return match quick_start(messages) {
            0 => Plan::All,
            count => Plan::QuickAsk {
                count,
                through: messages[count - 1].id().to_owned(),
            },
        };
    }
    let entry = saved(chat, destination);
    let summary = unchosen_summary(&context::active(chat), entry.as_ref(), messages);
    let Some(last) = last_foreign(messages, destination).max(summary) else {
        return Plan::All;
    };
    let covered = entry
        .filter(|_| summary.is_none())
        .and_then(|(choice, through, _)| {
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

/// [`refusal`], naming a summary saved on this PC when that is what needs the choice.
pub fn ask(chat: &Chat, destination: &Destination, through: &str) -> String {
    let messages = chat.messages();
    let foreign = messages
        .iter()
        .position(|m| m.id() == through)
        .is_some_and(|at| owners(messages)[at].is_some_and(|m| !m.is(destination)));
    if foreign {
        return refusal(destination, through);
    }
    format!(
        "This chat has a summary saved on this PC that {origin} has not seen. Choose whether to send them to {origin} before this reply. ({MARK} {through}{})",
        mark_address(destination),
        origin = destination.origin,
    )
}

/// The refusal while no choice is saved. Plain words first; the page reads the mark at the end.
pub fn refusal(destination: &Destination, through: &str) -> String {
    format!(
        "This chat's earlier messages were for another computer. Choose whether to send them to {} before this reply. ({MARK} {through}{})",
        destination.origin,
        mark_address(destination)
    )
}

/// How many of `messages` (from the start) may not go to `destination`, and whether that is
/// because no choice is saved yet (`Some(through)`). For copies of a chat that go elsewhere:
/// Side Chat's background and a summary's transcript. Messages before a quick ask are not for
/// anyone else, so they are not counted: Side Chat may read the whole day's questions.
pub fn left_out(
    chat: &Chat,
    messages: &[Message],
    destination: &Destination,
) -> (usize, Option<String>) {
    match plan(chat, messages, destination) {
        Plan::All | Plan::Included { .. } | Plan::QuickAsk { .. } => (0, None),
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
        Plan::Ask { through } => Err(ask(chat, destination, &through)),
        _ => Ok(()),
    }
}

/// Ends a refusal about a question's files, so the page can ask:
/// `(resendFiles <message id> <connection id> <names>)`, where `<names>` is a JSON list of the
/// file names, so a name holding a comma or a bracket is still one name.
const FILES_MARK: &str = "resendFiles";

/// H6: your answer for one question's files when that question is sent again to another
/// computer (Edit, Retry, Regenerate). It names the question, so it covers only that resend.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resend {
    pub message_id: Option<String>,
    pub keep: bool,
    /// The connection the question was about (from the refusal's mark).
    pub address: Option<String>,
    /// The file names the question listed (from the refusal's mark). The answer covers exactly
    /// those files: if the question's files differ now, it asks again.
    pub files: Option<Vec<String>>,
}

impl Resend {
    /// Whether this answer is for `message_id` with exactly the files `names`, and if so whether
    /// its files may go.
    fn for_message(&self, message_id: &str, names: &[String]) -> Option<bool> {
        (self.message_id.as_deref() == Some(message_id) && self.files.as_deref() == Some(names))
            .then_some(self.keep)
    }
}

/// Whether you already chose to send `message`'s files to `destination` (this connection).
fn files_sent_to(message: &Message, destination: &Destination) -> bool {
    let Some(address) = destination.address_id.as_deref() else {
        return false;
    };
    message
        .get(FILES_SENT_TO)
        .and_then(JsonValue::as_array)
        .is_some_and(|list| {
            list.iter().filter_map(JsonValue::as_object).any(|entry| {
                let field = |key: &str| entry.get(key).and_then(JsonValue::as_str);
                field("origin") == Some(destination.origin.as_str())
                    && field("address") == Some(address)
            })
        })
}

/// H6: records on `message` that you chose to send its files to `destination`, so the next
/// Retry or Regenerate there sends them without asking again. Only for a connection with a
/// lasting id; the oldest entries go past [`MAX_FILES_SENT_TO`].
pub fn note_files_sent(message: &mut Message, destination: &Destination) {
    if destination.address_id.is_none() || files_sent_to(message, destination) {
        return;
    }
    let mut list: Vec<JsonValue> = message
        .get(FILES_SENT_TO)
        .and_then(JsonValue::as_array)
        .map(|list| list.to_vec())
        .unwrap_or_default();
    list.push(recipient(destination));
    let extra = list.len().saturating_sub(MAX_FILES_SENT_TO);
    list.drain(..extra);
    message.set(FILES_SENT_TO, JsonValue::Array(list));
}

/// The names of the files attached to `messages[index]` when sending it again to
/// `destination` would give them to a machine other than the one they were sent for.
/// Empty when there is nothing to ask.
pub fn foreign_files(messages: &[Message], index: usize, destination: &Destination) -> Vec<String> {
    let message = &messages[index];
    if !destination.remote || message.attachments().is_empty() {
        return Vec::new();
    }
    if owners(messages)[index].is_some_and(|machine| machine.is(destination))
        || files_sent_to(message, destination)
    {
        return Vec::new();
    }
    message
        .attachments()
        .iter()
        .map(|file| {
            file.as_object()
                .and_then(|f| f.get("name"))
                .and_then(JsonValue::as_str)
                .unwrap_or("file")
                .to_owned()
        })
        .collect()
}

/// The refusal while no answer names this question's files. Plain words first, then the mark,
/// which carries the names as a JSON list (never joined into the words, where a name with a
/// comma would read as two files).
pub fn files_refusal(destination: &Destination, message_id: &str, names: &[String]) -> String {
    format!(
        "This message's files were for another computer. Choose whether to send them to {} too. ({FILES_MARK} {message_id}{} {})",
        destination.origin,
        mark_address(destination),
        serde_json::Value::from(names.to_vec())
    )
}

/// H6: whether `messages[index]`'s files may go to `destination` with this resend: `Ok(true)`
/// keeps them, `Ok(false)` leaves them out (you chose that for this question), and an error
/// asks first.
pub fn resend_files(
    messages: &[Message],
    index: usize,
    destination: &Destination,
    answer: &Resend,
) -> Result<bool, String> {
    let names = foreign_files(messages, index, destination);
    if names.is_empty() {
        return Ok(true);
    }
    let id = messages[index].id();
    let keep = answer
        .for_message(id, &names)
        .ok_or_else(|| files_refusal(destination, id, &names))?;
    same_connection(destination, answer.address.as_deref())?;
    Ok(keep)
}

/// H6: "Start fresh" leaves out every message up to the switch. Answering again a question
/// that it left out would replay it, so that is refused with what to do instead.
pub fn fresh_covers_question(
    chat: &Chat,
    messages: &[Message],
    destination: &Destination,
) -> Result<(), String> {
    match plan(chat, messages, destination) {
        Plan::Withhold { count, .. } if count >= messages.len() => Err(format!(
            "You chose to start fresh on {}, so this question stays on the computer it was for. Ask it again as a new message, or edit it.",
            destination.origin
        )),
        _ => Ok(()),
    }
}

/// M7: Approve plan asks the recipient to carry out the plan in `plan_id`, so the plan must be
/// the chat's last reply and part of what goes to `destination`.
pub fn plan_visible(chat: &Chat, plan_id: &str, destination: &Destination) -> Result<(), String> {
    let messages = chat.messages();
    let ready = messages.last().is_some_and(|last| {
        last.id() == plan_id
            && last.role() == "assistant"
            && last
                .get("agent")
                .and_then(JsonValue::as_object)
                .and_then(|agent| agent.get("planReady"))
                .and_then(JsonValue::as_bool)
                == Some(true)
    });
    if !ready {
        return Err(PLAN_GONE.into());
    }
    // F7: a summary in its place means the model gets the summary, not the plan.
    let at = messages.len() - 1;
    if context::active(chat)
        .iter()
        .any(|a| a.first <= at && at <= a.last)
    {
        return Err(PLAN_SUMMARISED.into());
    }
    match plan(chat, messages, destination) {
        Plan::All | Plan::Included { .. } | Plan::QuickAsk { .. } => Ok(()),
        Plan::Withhold { count, .. } if count < messages.len() => Ok(()),
        Plan::Ask { through } => Err(ask(chat, destination, &through)),
        Plan::Withhold { .. } => Err(format!(
            "You chose to start fresh on {}, so it can't see this plan. Nothing was sent and the permission mode was not changed. Approve it with a model on the computer that wrote it, or ask for a new plan here.",
            destination.origin
        )),
    }
}

/// Leaves the first `count` messages out of the model's copy, with any summary that reaches
/// into them (its text was written from them). Returns how many messages were left out.
/// `role` says why ([`WITHHELD`] or [`WITHHELD_QUICK`]).
pub fn withhold(
    history: &mut [HistoryMessage],
    active: &mut Vec<Active>,
    count: usize,
    role: &str,
) -> usize {
    let mut count = count.min(history.len());
    for summary in active.iter() {
        let span = summary.span();
        if span.first < count {
            count = count.max((span.last + 1).min(history.len()));
        }
    }
    active.retain(|summary| summary.span().first >= count);
    for message in history.iter_mut().take(count) {
        message.role = role.to_owned();
        message.content.clear();
        message.images.clear();
    }
    count
}

/// The record's note for "What was sent".
pub fn record(plan: &Plan, destination: &Destination, withheld: usize) -> Option<Value> {
    let (choice, through) = match plan {
        Plan::Included { through } => (Choice::Include.id(), through),
        Plan::Withhold { through, .. } => (Choice::Fresh.id(), through),
        Plan::QuickAsk { through, .. } => (QUICK_CHOICE, through),
        Plan::All | Plan::Ask { .. } => return None,
    };
    Some(json!({
        "choice": choice,
        "through": through,
        "origin": destination.origin,
        "withheld": withheld,
    }))
}

impl ChatService {
    /// H11: whether the chat's history choice for `destination` is still the one a running
    /// reply started with (`recorded`, its record's `historyChoice`). Checked before each
    /// attempt to another computer, so choosing "Start fresh" during a retry's wait stops it.
    pub(super) fn history_unchanged(
        &self,
        chat_id: &str,
        destination: &Destination,
        recorded: Option<&Value>,
    ) -> bool {
        let Ok(Some(chat)) = self.store.get(chat_id) else {
            return false;
        };
        let field = |key: &str| recorded.and_then(|r| r.get(key)).and_then(Value::as_str);
        match plan(&chat, chat.messages(), destination) {
            Plan::All => recorded.is_none(),
            Plan::Included { through } => {
                field("choice") == Some("include") && field("through") == Some(through.as_str())
            }
            Plan::Withhold { through, .. } => {
                field("choice") == Some("fresh") && field("through") == Some(through.as_str())
            }
            // A quick ask leaves messages out only on this PC, which asks for no choice.
            Plan::Ask { .. } | Plan::QuickAsk { .. } => false,
        }
    }

    /// [`Self::choose_history_for`] for the connection in use now.
    #[cfg(test)]
    pub fn choose_history(
        &self,
        chat_id: &str,
        model: &str,
        choice: &str,
        through: &str,
    ) -> Result<Value, String> {
        let settings = self.settings.get().map_err(store_error)?;
        let address =
            remote_ollama::Destination::from_id(&self.settings, &settings, &self.client, model)
                .ok()
                .and_then(|destination| destination.address_id);
        self.choose_history_for(chat_id, model, choice, through, address.as_deref())
    }

    /// Saves your choice for this chat's earlier messages and the computer behind `model`.
    /// `through` is the message named by the refusal; it must still be in the chat and belong
    /// to another machine, so a choice is never stretched over messages you have not seen.
    /// `address` is the connection the refusal named: if it changed meanwhile, nothing is saved.
    pub fn choose_history_for(
        &self,
        chat_id: &str,
        model: &str,
        choice: &str,
        through: &str,
        address: Option<&str>,
    ) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        // These two name no message: they are about whatever is saved for the connection.
        match choice {
            SAVED => return self.saved_history_choice(chat_id, model),
            FORGET => return self.forget_history_choice(chat_id, model, address),
            _ => {}
        }
        if !is_valid_message_id(through) {
            return Err("Invalid message id".to_owned());
        }
        if choice == UNDO {
            return self.undo_history_choice(chat_id, model, through, address);
        }
        let choice = Choice::parse(choice)?;
        let settings = self.settings.get().map_err(store_error)?;
        let destination =
            remote_ollama::Destination::from_id(&self.settings, &settings, &self.client, model)?;
        if !destination.remote {
            return Err("This model runs on this PC, so there is nothing to choose.".into());
        }
        usable(&destination)?;
        same_connection(&destination, address)?;
        let origin = destination.origin.clone();
        let mut problem = None;
        self.store
            .update(chat_id, |chat| {
                if let Some(reason) = chat.read_only_reason() {
                    problem = Some(reason);
                    return false;
                }
                let owners = owners(chat.messages());
                let active = context::active(chat);
                let at = chat.messages().iter().position(|m| m.id() == through);
                let foreign = at.is_some_and(|at| {
                    owners[at].is_some_and(|m| !m.is(&destination))
                        || active.iter().any(|a| a.last == at)
                });
                if !foreign {
                    problem = Some("This chat changed. Send your message again.".to_owned());
                    return false;
                }
                let mut all = chat
                    .get(KEY)
                    .map(JsonValue::to_serde_json)
                    .filter(Value::is_object)
                    .unwrap_or_else(|| json!({}));
                // The summaries up to `through` are part of what you chose about.
                let summaries: Vec<&str> = active
                    .iter()
                    .filter(|a| at.is_some_and(|at| a.last <= at))
                    .map(|a| a.summary.id.as_str())
                    .collect();
                // F10: the choice it replaces, so a request you then cancel can put it back.
                let mut previous = all.get(origin.as_str()).cloned().unwrap_or(Value::Null);
                if let Some(entry) = previous.as_object_mut() {
                    entry.remove(PREVIOUS);
                }
                all[origin.as_str()] = json!({
                    "choice": choice.id(),
                    "through": through,
                    "address": destination.address_id,
                    "at": now_iso(),
                    SUMMARIES_CHOSEN: summaries,
                    PREVIOUS: previous,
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

    /// F10: puts back the choice that the one for `through` replaced (none, if there was none),
    /// when the request it was made for was cancelled before anything was sent. Only the latest
    /// choice can be undone, once, and only for the same connection.
    fn undo_history_choice(
        &self,
        chat_id: &str,
        model: &str,
        through: &str,
        address: Option<&str>,
    ) -> Result<Value, String> {
        let settings = self.settings.get().map_err(store_error)?;
        let destination =
            remote_ollama::Destination::from_id(&self.settings, &settings, &self.client, model)?;
        if !destination.remote {
            return Err("This model runs on this PC, so there is nothing to choose.".into());
        }
        same_connection(&destination, address)?;
        let origin = destination.origin.clone();
        let mut undone = false;
        let mut problem = None;
        self.store
            .update(chat_id, |chat| {
                if let Some(reason) = chat.read_only_reason() {
                    problem = Some(reason);
                    return false;
                }
                let Some(mut all) = chat
                    .get(KEY)
                    .map(JsonValue::to_serde_json)
                    .filter(Value::is_object)
                else {
                    return false;
                };
                let Some(entry) = all.get(origin.as_str()).and_then(Value::as_object) else {
                    return false;
                };
                if entry.get("through").and_then(Value::as_str) != Some(through)
                    || entry.get("address").and_then(Value::as_str) != address
                    || !entry.contains_key(PREVIOUS)
                {
                    return false;
                }
                let previous = entry[PREVIOUS].clone();
                let map = all.as_object_mut().expect("checked above");
                if previous.is_object() {
                    map.insert(origin.clone(), previous);
                } else {
                    map.remove(origin.as_str());
                }
                if map.is_empty() {
                    chat.remove(KEY);
                } else {
                    chat.set(KEY, JsonValue::from(all));
                }
                undone = true;
                true
            })
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        if let Some(problem) = problem {
            return Err(problem);
        }
        Ok(json!({ "choice": UNDO, "origin": origin, "undone": undone }))
    }
    /// What this chat has saved for the computer behind `model`, for the control that shows
    /// it: `{ saved: null }` when nothing is saved for the connection in use now (or the model
    /// runs on this PC, or the chat is read-only), else `{ saved: { choice, through,
    /// throughAt, at, origin, address } }`. `throughAt` is when the last message the choice
    /// covers was written; `address` is the connection, which `forget` must name.
    fn saved_history_choice(&self, chat_id: &str, model: &str) -> Result<Value, String> {
        let settings = self.settings.get().map_err(store_error)?;
        let destination =
            remote_ollama::Destination::from_id(&self.settings, &settings, &self.client, model)?;
        let chat = self
            .store
            .get(chat_id)
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        let found = (destination.remote && chat.read_only_reason().is_none())
            .then(|| saved(&chat, &destination))
            .flatten();
        let Some((choice, through, _)) = found else {
            return Ok(json!({ "saved": null }));
        };
        let text = |value: Option<&JsonValue>| value.and_then(JsonValue::as_str).map(str::to_owned);
        let through_at = text(
            chat.messages()
                .iter()
                .find(|m| m.id() == through)
                .and_then(|m| m.get("createdAt")),
        );
        let at = text(
            chat.get(KEY)
                .and_then(JsonValue::as_object)
                .and_then(|all| all.get(destination.origin.as_str()))
                .and_then(JsonValue::as_object)
                .and_then(|entry| entry.get("at")),
        );
        Ok(json!({ "saved": {
            "choice": choice.id(),
            "through": through,
            "throughAt": through_at,
            "at": at,
            "origin": destination.origin,
            "address": destination.address_id,
        } }))
    }

    /// "Ask next time": deletes this chat's saved choice for the computer behind `model`,
    /// with the choice it replaced (the undo backup), so the next request there asks again.
    /// Only the entry for the connection in use now goes; other chats and connections keep
    /// theirs. `address` is the connection the control showed: if it changed, nothing is
    /// removed (the new connection has nothing saved anyway). Answers `{ choice: "forget",
    /// origin, forgotten }`, `forgotten: false` when nothing was saved.
    fn forget_history_choice(
        &self,
        chat_id: &str,
        model: &str,
        address: Option<&str>,
    ) -> Result<Value, String> {
        let settings = self.settings.get().map_err(store_error)?;
        let destination =
            remote_ollama::Destination::from_id(&self.settings, &settings, &self.client, model)?;
        if !destination.remote {
            return Err("This model runs on this PC, so there is nothing to choose.".into());
        }
        same_connection(&destination, address)?;
        let origin = destination.origin.clone();
        let mut forgotten = false;
        let mut problem = None;
        self.store
            .update(chat_id, |chat| {
                if let Some(reason) = chat.read_only_reason() {
                    problem = Some(reason);
                    return false;
                }
                let Some(mut all) = chat
                    .get(KEY)
                    .map(JsonValue::to_serde_json)
                    .filter(Value::is_object)
                else {
                    return false;
                };
                let map = all.as_object_mut().expect("checked above");
                let ours = map
                    .get(origin.as_str())
                    .and_then(|entry| entry.get("address"))
                    .and_then(Value::as_str)
                    == address;
                if !ours {
                    return false;
                }
                map.remove(origin.as_str());
                if map.is_empty() {
                    chat.remove(KEY);
                } else {
                    chat.set(KEY, JsonValue::from(all));
                }
                forgotten = true;
                true
            })
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        if let Some(problem) = problem {
            return Err(problem);
        }
        Ok(json!({ "choice": FORGET, "origin": origin, "forgotten": forgotten }))
    }
}
