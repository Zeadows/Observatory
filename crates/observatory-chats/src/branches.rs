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
//!   [`Chat::show_message`] does the same for a version several choices away (the branch tree,
//!   [`Chat::branch_tree`]).
//! - Versions of one message are ordered by `createdAt` (then id), so "1/3" is the oldest.
//! - **No branches = no key.** A chat that never had a version has no `branches` key, so its
//!   file is byte-for-byte what it was; the key is removed again when it empties.
//! - Entries that are not well formed are kept as they are and ignored. If `branches` is
//!   present but not a list (damaged by hand or by another tool; a newer Observatory's chats are
//!   read-only before this runs), the next edit, regenerate or switch first moves that value,
//!   untouched, to `branchesDamaged` (`branchesDamaged2`, … if taken) and then carries on, so
//!   nothing is lost and the chat is not locked. [`Chat::versions_notice`] says so in one line.
//! - **A version after the end.** If a regenerate never produced a new reply (the app closed
//!   mid-way), the old reply is stored as a child of the last message shown, with nothing shown
//!   in its place. [`Chat::hidden_after_end`] lists such versions so the page can offer them
//!   ([`Chat::switch_version`] brings one back); nothing is restored on its own.
//!
//! LOCAL keeps keys it does not know, so a chat with versions stays readable there (it sees the
//! active path). The trash and backups move the whole file, so versions go with it.

use crate::chat::{Chat, Message};
use crate::json::{JsonObject, JsonValue};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// The top-level key that holds the versions not shown.
pub const BRANCHES: &str = "branches";

/// Where a `branches` value that is not a list is kept (S6a review: never lost, never locking).
pub const BRANCHES_DAMAGED: &str = "branchesDamaged";

/// The one-line notice while `branches` is not a list (nothing has been moved yet).
pub const VERSIONS_UNREADABLE: &str = "Saved versions in this chat could not be read. They are kept in the file and set aside the next time you edit, regenerate or switch.";
/// The one-line notice once such a value has been set aside.
pub const VERSIONS_SET_ASIDE: &str = "Some saved versions in this chat could not be read, so they were set aside in the file (under \"branchesDamaged\"). New versions work as usual.";

/// One message of the active path that has other versions: which one is shown (`index`,
/// 1-based) of how many (`count`), and every version's message id in order (`ids`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Versions {
    pub message_id: String,
    pub index: usize,
    pub count: usize,
    pub ids: Vec<String>,
}

/// What showing a version answers when the chat has no such message (or no path to it).
const VERSION_GONE: &str = "That version is no longer in this chat";

/// One row of the branch tree (S15): a run of messages with no choice in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchRow {
    /// The run's message ids, in order (never empty).
    pub ids: Vec<String>,
    /// The row this one continues, as an index into the tree. `None` at the chat's start.
    pub parent: Option<usize>,
    pub depth: usize,
    /// Which version it is (1-based, oldest first) of how many.
    pub index: usize,
    pub count: usize,
    /// Part of the conversation shown.
    pub shown: bool,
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

/// A branch the tree has still to walk: its first message, the row it continues, its depth, its
/// 1-based place among its versions and how many there are.
type Todo<'a> = (&'a str, Option<usize>, usize, usize, usize);

/// Queues the versions that follow `parent`, so that the oldest is taken first.
fn push_children<'a>(
    children: &mut HashMap<Option<&'a str>, Vec<&'a str>>,
    todo: &mut Vec<Todo<'a>>,
    parent: Option<&'a str>,
    row: Option<usize>,
    depth: usize,
) {
    let list = children.remove(&parent).unwrap_or_default();
    let count = list.len();
    for (i, id) in list.into_iter().enumerate().rev() {
        todo.push((id, row, depth, i + 1, count));
    }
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
    /// The stored list. A `branches` value that is not a list is first moved, untouched, to
    /// [`BRANCHES_DAMAGED`] (or `branchesDamaged2`, … when that is taken), so it is never lost
    /// or overwritten and versions carry on from an empty list.
    fn branch_list(&mut self) -> Result<Vec<JsonValue>, String> {
        match self.get(BRANCHES) {
            None => Ok(Vec::new()),
            Some(JsonValue::Array(list)) => Ok(list.clone()),
            Some(other) => {
                let value = other.clone();
                let mut key = BRANCHES_DAMAGED.to_owned();
                let mut n = 2;
                while self.get(&key).is_some() {
                    key = format!("{BRANCHES_DAMAGED}{n}");
                    n += 1;
                }
                self.set(&key, value);
                self.remove(BRANCHES);
                Ok(Vec::new())
            }
        }
    }

    /// A one-line notice for the page when this chat's saved versions could not be read
    /// (see the module notes), else `None`.
    pub fn versions_notice(&self) -> Option<&'static str> {
        match self.get(BRANCHES) {
            Some(JsonValue::Array(_)) | None => {
                self.get(BRANCHES_DAMAGED).map(|_| VERSIONS_SET_ASIDE)
            }
            Some(_) => Some(VERSIONS_UNREADABLE),
        }
    }

    /// Versions stored after the last message shown (a regenerate that never produced a reply):
    /// the last shown message's id (`None` for an empty chat) and their ids, oldest first.
    /// `None` when there are none.
    pub fn hidden_after_end(&self) -> Option<(Option<String>, Vec<String>)> {
        let Some(JsonValue::Array(list)) = self.get(BRANCHES) else {
            return None;
        };
        let last = self.messages().last().map(Message::id);
        let shown: HashSet<&str> = self.messages().iter().map(Message::id).collect();
        let mut found: Vec<(&str, &str)> = list
            .iter()
            .filter_map(|e| {
                let (parent, id) = entry_parts(e)?;
                (parent == last && !shown.contains(id)).then(|| (entry_created(e), id))
            })
            .collect();
        if found.is_empty() {
            return None;
        }
        found.sort_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(b.1)));
        found.dedup_by(|a, b| a.1 == b.1);
        Some((
            last.map(str::to_owned),
            found.into_iter().map(|(_, id)| id.to_owned()).collect(),
        ))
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

    /// Moves `messages[index..]` into `branches` (keeping them as versions), so a new version can
    /// follow `messages[..index]`. Nothing happens when `index` is at or past the end. A
    /// `branches` value that is not a list is set aside first (see [`BRANCHES_DAMAGED`]).
    pub fn fork_at(&mut self, index: usize) -> Result<(), String> {
        if index >= self.messages().len() {
            return Ok(());
        }
        let mut list = self.branch_list()?;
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
        if self.messages().iter().any(|m| m.id() == message_id) {
            return Ok(()); // already shown
        }
        let parents = self.parents();
        let Some(parent) = parents.get(message_id) else {
            return Err(VERSION_GONE.to_owned());
        };
        if let Some(p) = parent
            && !self.messages().iter().any(|m| m.id() == p)
        {
            return Err("That version belongs to a part of the chat that isn't shown".to_owned());
        }
        self.show_message(message_id)
    }

    /// Shows the branch that `message_id` is in, however many choices away it is (S15: the
    /// branch tree). The messages between it and the conversation shown come back with it, then
    /// the continuation it had when it was last shown. The conversation shown from that point is
    /// kept as a version. `Err` (nothing changed) when no path from the chat's start reaches it.
    pub fn show_message(&mut self, message_id: &str) -> Result<(), String> {
        if self.messages().iter().any(|m| m.id() == message_id) {
            return Ok(()); // already shown
        }
        let parents = self.parents();
        // From the wanted message up to the first one that is shown.
        let mut chain: Vec<String> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        let mut at = message_id;
        let from = loop {
            let Some(parent) = parents.get(at) else {
                return Err(VERSION_GONE.to_owned());
            };
            if !seen.insert(at) {
                return Err(VERSION_GONE.to_owned()); // a damaged file's loop
            }
            chain.push(at.to_owned());
            match parent {
                None => break 0,
                Some(p) => match self.messages().iter().position(|m| m.id() == p) {
                    Some(i) => break i + 1,
                    None => at = p,
                },
            }
        };
        self.fork_at(from)?;
        let mut list = self.branch_list()?;
        let mut parent = from
            .checked_sub(1)
            .map(|i| self.messages()[i].id().to_owned());
        loop {
            // The chosen messages first; then, step by step, the newest stored child of the
            // message just shown (the continuation that was shown last).
            let want = chain.pop();
            let pick = list.iter().rposition(|e| {
                entry_parts(e).is_some_and(|(p, id)| {
                    p == parent.as_deref() && want.as_deref().is_none_or(|w| w == id)
                })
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
        }
        self.put_branch_list(list);
        Ok(())
    }

    /// Every message's parent (`None` for a first message), shown or not. A message that is
    /// shown keeps its place in the conversation if a damaged file also lists it as hidden.
    pub fn parents(&self) -> HashMap<String, Option<String>> {
        let mut out = HashMap::new();
        if let Some(JsonValue::Array(list)) = self.get(BRANCHES) {
            for (parent, id) in list.iter().filter_map(entry_parts) {
                // The newest entry of an id counts, as when a version is shown again.
                out.insert(id.to_owned(), parent.map(str::to_owned));
            }
        }
        let mut parent: Option<String> = None;
        for m in self.messages() {
            out.insert(m.id().to_owned(), parent.replace(m.id().to_owned()));
        }
        out
    }

    /// The ids on the same branch line as `message_id`: itself, every message before it and
    /// every message that follows it in any branch. A message outside this set belongs to
    /// another branch (S15: the undo rule). Just the id itself when it isn't in the chat.
    pub fn same_line(&self, message_id: &str) -> HashSet<String> {
        Self::line_in(&self.parents(), message_id)
    }

    /// [`Self::same_line`] with [`Self::parents`] already read, for asking about many messages.
    pub fn line_in(parents: &HashMap<String, Option<String>>, message_id: &str) -> HashSet<String> {
        let mut line = HashSet::from([message_id.to_owned()]);
        let mut at = parents.get(message_id).cloned().flatten();
        while let Some(id) = at {
            at = parents.get(&id).cloned().flatten();
            if !line.insert(id) {
                break; // a damaged file's loop
            }
        }
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for (id, parent) in parents {
            if let Some(p) = parent {
                children.entry(p).or_default().push(id);
            }
        }
        let mut todo = vec![message_id];
        while let Some(id) = todo.pop() {
            for child in children.get(id).into_iter().flatten() {
                if line.insert((*child).to_owned()) {
                    todo.push(child);
                }
            }
        }
        line
    }

    /// The chat as a tree of branches (S15), parents before children, each choice's versions
    /// oldest first. Empty for an empty chat; one row when there are no versions.
    pub fn branch_tree(&self) -> Vec<BranchRow> {
        let shown: HashSet<&str> = self.messages().iter().map(Message::id).collect();
        let parents = self.parents();
        let stored = self.branch_messages();
        let created: HashMap<&str, &str> = stored
            .iter()
            .chain(self.messages())
            .map(|m| (m.id(), m.created_at()))
            .collect();
        let mut children: HashMap<Option<&str>, Vec<&str>> = HashMap::new();
        for (id, parent) in &parents {
            children.entry(parent.as_deref()).or_default().push(id);
        }
        for list in children.values_mut() {
            list.sort_by_key(|id| (created.get(id).copied().unwrap_or(""), *id));
        }
        let mut rows: Vec<BranchRow> = Vec::new();
        let mut todo: Vec<Todo> = Vec::new();
        push_children(&mut children, &mut todo, None, None, 0);
        while let Some((first, parent, depth, index, count)) = todo.pop() {
            let row = rows.len();
            let is_shown = shown.contains(first);
            let mut ids = vec![first.to_owned()];
            let mut last = first;
            loop {
                let before = todo.len();
                push_children(&mut children, &mut todo, Some(last), Some(row), depth + 1);
                // One child in the same state (shown or not) continues this row.
                if todo.len() != before + 1 {
                    break;
                }
                let Some(&(next, ..)) = todo.last() else {
                    break;
                };
                if shown.contains(next) != is_shown {
                    break;
                }
                todo.pop();
                ids.push(next.to_owned());
                last = next;
            }
            rows.push(BranchRow {
                ids,
                parent,
                depth,
                index,
                count,
                shown: is_shown,
            });
        }
        rows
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
