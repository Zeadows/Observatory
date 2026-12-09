//! Versions of messages (review stage S6a): editing a question or regenerating a reply keeps
//! the old version instead of deleting it, and the owner can switch between versions.
//!
//! # How it is stored
//! The chat's `messages` list stays exactly what it always was: the conversation shown now
//! (the *active path*). LOCAL, exports, "What was sent", summaries and every older reader keep
//! working on it unchanged.
//!
//! The versions that are not shown live under one additive top-level key, `branches`: a list
//! of `{ "parent": <id of the message before it> | null, "message": { ...the message... } }`.
//! `parent: null` means the message would be the first in the chat. Together with the active
//! path (where each message's parent is simply the one before it) this is a tree: the
//! *versions* of a message are the messages that share its parent.
//!
//! - **Editing** message `i` (or regenerating reply `i`) moves `messages[i..]` into `branches`
//!   ([`Chat::fork_at`]), in order, each with its parent; the new version is then appended.
//! - **Switching** to another version ([`Chat::switch_version`]) moves the current tail from that
//!   point into `branches` the same way, then takes the chosen version back out, followed by its
//!   most recently shown continuation (the newest child entry at each step), until the path ends.
//! - Versions of one message are ordered by `createdAt` (then id), so "1/3" is the oldest.
//! - **No branches = no key.** A chat that never had a version has no `branches` key, so its
//!   file is byte-for-byte what it was; the key is removed again when it empties.
//! - Entries that are not well formed are kept as they are and ignored. If `branches` is
//!   present but not a list, nothing is branched (the chat is not changed) rather than risk
//!   overwriting data this build does not understand.
//!
//! LOCAL keeps keys it does not know, so a chat with versions stays readable there (it sees the
//! active path). The trash and backups move the whole file, so versions go with it.

use crate::chat::{Chat, Message};
use crate::json::{JsonObject, JsonValue};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// The top-level key that holds the versions not shown.
pub const BRANCHES: &str = "branches";

/// The reason a change is refused when `branches` exists but is not a list.
const UNREADABLE: &str = "This chat's saved versions are in a form this version of Observatory can't read, so it was not changed.";

/// One message of the active path that has other versions: which one is shown (`index`,
/// 1-based) of how many (`count`), and every version's message id in order (`ids`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Versions {
    pub message_id: String,
    pub index: usize,
    pub count: usize,
    pub ids: Vec<String>,
}

/// A well-formed entry's parent and message id.
fn entry_parts(entry: &JsonValue) -> Option<(Option<&str>, &str)> {
    let o = entry.as_object()?;
    let parent = match o.get("parent") {
        None | Some(JsonValue::Null) => None,
        Some(JsonValue::String(p)) => Some(p.as_str()),
        Some(_) => return None,
    };
    let id = o.get("message")?.as_object()?.get("id")?.as_str()?;
    Some((parent, id))
}

fn entry_created(entry: &JsonValue) -> &str {
    entry
        .as_object()
        .and_then(|o| o.get("message"))
        .and_then(JsonValue::as_object)
        .and_then(|m| m.get("createdAt"))
        .and_then(JsonValue::as_str)
        .unwrap_or("")
}

fn new_entry(parent: Option<&str>, message: Message) -> JsonValue {
    let mut o = JsonObject::new();
    o.insert(
        "parent",
        parent.map(JsonValue::from).unwrap_or(JsonValue::Null),
    );
    o.insert("message", JsonValue::Object(message.into_fields()));
    JsonValue::Object(o)
}

impl Chat {
    /// The stored list, or `Err` when the key is there but is not a list.
    fn branch_list(&self) -> Result<Vec<JsonValue>, String> {
        match self.get(BRANCHES) {
            None => Ok(Vec::new()),
            Some(JsonValue::Array(list)) => Ok(list.clone()),
            Some(_) => Err(UNREADABLE.to_owned()),
        }
    }

    fn put_branch_list(&mut self, list: Vec<JsonValue>) {
        if list.is_empty() {
            self.remove(BRANCHES);
        } else {
            self.set(BRANCHES, JsonValue::Array(list));
        }
    }

    /// How many messages are stored as versions that are not shown (well-formed entries).
    pub fn branch_count(&self) -> usize {
        match self.get(BRANCHES) {
            Some(JsonValue::Array(list)) => list.iter().filter_map(entry_parts).count(),
            _ => 0,
        }
    }

    /// Whether [`Chat::fork_at`] can keep versions in this chat (`branches` is absent or a list).
    /// `Err` says why not.
    pub fn can_branch(&self) -> Result<(), String> {
        self.branch_list().map(|_| ())
    }

    /// Moves `messages[index..]` into `branches` (keeping them as versions), so a new version can
    /// follow `messages[..index]`. Nothing happens when `index` is at or past the end. Refused,
    /// with nothing changed, when `branches` cannot be read.
    pub fn fork_at(&mut self, index: usize) -> Result<(), String> {
        let mut list = self.branch_list()?;
        if index >= self.messages().len() {
            return Ok(());
        }
        let tail = self.messages_mut().split_off(index);
        let mut parent = index
            .checked_sub(1)
            .map(|i| self.messages()[i].id().to_owned());
        for message in tail {
            let id = message.id().to_owned();
            list.push(new_entry(parent.as_deref(), message));
            parent = Some(id);
        }
        self.put_branch_list(list);
        Ok(())
    }

    /// Shows the version `message_id` (a stored version of a message on the active path): the
    /// current conversation from that point is kept as a version, and the chosen one comes back
    /// with the continuation it had when it was last shown. `Err` (nothing changed) when there is
    /// no such version or it does not sit next to the conversation shown.
    pub fn switch_version(&mut self, message_id: &str) -> Result<(), String> {
        let list = self.branch_list()?;
        if self.messages().iter().any(|m| m.id() == message_id) {
            return Ok(()); // already shown
        }
        let Some(parent) = list
            .iter()
            .filter_map(entry_parts)
            .find(|(_, id)| *id == message_id)
            .map(|(p, _)| p.map(str::to_owned))
        else {
            return Err("That version is no longer in this chat".to_owned());
        };
        let at = match &parent {
            None => 0,
            Some(p) => match self.messages().iter().position(|m| m.id() == p) {
                Some(i) => i + 1,
                None => {
                    return Err(
                        "That version belongs to a part of the chat that isn't shown".to_owned(),
                    );
                }
            },
        };
        self.fork_at(at)?;
        let mut list = self.branch_list()?;
        let mut want: Option<String> = Some(message_id.to_owned());
        let mut parent = parent;
        loop {
            // The chosen version first; then, step by step, the newest stored child of the
            // message just shown (the continuation that was shown last).
            let pick = list.iter().enumerate().rev().find_map(|(i, e)| {
                let (p, id) = entry_parts(e)?;
                let fits = match &want {
                    Some(w) => id == w,
                    None => p == parent.as_deref(),
                };
                (fits && p == parent.as_deref()).then_some(i)
            });
            let Some(i) = pick else { break };
            let JsonValue::Object(mut entry) = list.remove(i) else {
                break;
            };
            let Some(JsonValue::Object(fields)) = entry.remove("message") else {
                break;
            };
            let message = Message::from_object(fields);
            parent = Some(message.id().to_owned());
            self.messages_mut().push(message);
            want = None;
        }
        self.put_branch_list(list);
        Ok(())
    }

    /// The messages of the active path that have other versions, in path order.
    pub fn versions(&self) -> Vec<Versions> {
        let Some(JsonValue::Array(list)) = self.get(BRANCHES) else {
            return Vec::new();
        };
        let shown: HashSet<&str> = self.messages().iter().map(Message::id).collect();
        let mut by_parent: HashMap<Option<&str>, Vec<(&str, &str)>> = HashMap::new();
        for entry in list {
            let Some((parent, id)) = entry_parts(entry) else {
                continue;
            };
            if shown.contains(id) {
                continue; // a duplicate of a shown message (damaged): ignored
            }
            by_parent
                .entry(parent)
                .or_default()
                .push((entry_created(entry), id));
        }
        let mut out = Vec::new();
        let mut parent: Option<&str> = None;
        for m in self.messages() {
            if let Some(others) = by_parent.get(&parent) {
                let mut all: Vec<(&str, &str)> = others.clone();
                all.push((m.created_at(), m.id()));
                all.sort_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(b.1)));
                all.dedup_by(|a, b| a.1 == b.1);
                if all.len() > 1 {
                    let ids: Vec<String> = all.iter().map(|(_, id)| (*id).to_owned()).collect();
                    let index = ids.iter().position(|id| id == m.id()).unwrap_or(0) + 1;
                    out.push(Versions {
                        message_id: m.id().to_owned(),
                        index,
                        count: ids.len(),
                        ids,
                    });
                }
            }
            parent = Some(m.id());
        }
        out
    }

    /// Every stored version that is not shown, as messages (well-formed entries only).
    pub fn branch_messages(&self) -> Vec<Message> {
        match self.get(BRANCHES) {
            Some(JsonValue::Array(list)) => list
                .iter()
                .filter(|e| entry_parts(e).is_some())
                .filter_map(|e| e.as_object()?.get("message")?.as_object().cloned())
                .map(Message::from_object)
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Changes every stored version that is not shown (an import renaming attachments).
    pub fn map_branch_messages(&mut self, mut change: impl FnMut(&mut Message)) {
        let Some(JsonValue::Array(list)) = self.get(BRANCHES) else {
            return;
        };
        let mut list = list.clone();
        for entry in &mut list {
            if entry_parts(entry).is_none() {
                continue;
            }
            let Some(o) = entry.as_object_mut() else {
                continue;
            };
            let Some(JsonValue::Object(fields)) = o.remove("message") else {
                continue;
            };
            let mut message = Message::from_object(fields);
            change(&mut message);
            o.insert("message", JsonValue::Object(message.into_fields()));
        }
        self.set(BRANCHES, JsonValue::Array(list));
    }

    /// Whether some path from the start of the chat, through any versions, begins with
    /// `messages` (compared with `same`). The active path is one such path.
    pub fn has_path_starting_with(
        &self,
        messages: &[Message],
        same: impl Fn(&Message, &Message) -> bool,
    ) -> bool {
        let stored = self.branch_messages();
        let parents: Vec<Option<String>> = match self.get(BRANCHES) {
            Some(JsonValue::Array(list)) => list
                .iter()
                .filter_map(entry_parts)
                .map(|(p, _)| p.map(str::to_owned))
                .collect(),
            _ => Vec::new(),
        };
        let shown = self.messages();
        let children = |parent: Option<&str>| -> Vec<&Message> {
            let mut out: Vec<&Message> = Vec::new();
            let at = match parent {
                None => Some(0),
                Some(p) => shown.iter().position(|m| m.id() == p).map(|i| i + 1),
            };
            if let Some(m) = at.and_then(|i| shown.get(i)) {
                out.push(m);
            }
            for (m, p) in stored.iter().zip(&parents) {
                if p.as_deref() == parent {
                    out.push(m);
                }
            }
            out
        };
        fn walk<'a>(
            want: &[Message],
            parent: Option<&str>,
            children: &dyn Fn(Option<&str>) -> Vec<&'a Message>,
            same: &dyn Fn(&Message, &Message) -> bool,
            depth: usize,
        ) -> bool {
            let Some(first) = want.first() else {
                return true;
            };
            // A path can't be longer than the messages there are (guards a damaged cycle).
            if depth > 100_000 {
                return false;
            }
            children(parent).into_iter().any(|c| {
                same(c, first) && walk(&want[1..], Some(c.id()), children, same, depth + 1)
            })
        }
        walk(messages, None, &children, &same, 0)
    }
}

#[cfg(test)]
#[path = "branches_tests.rs"]
mod tests;
