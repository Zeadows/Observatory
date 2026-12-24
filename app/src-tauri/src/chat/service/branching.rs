//! S15: branches of a chat, and replay.
//!
//! How branches are stored is in `observatory_chats::branches`; the design, and what every other
//! feature does with them, is in `docs/architecture/2026-12-24-branching-and-replay.md`.
//!
//! - **Showing a branch** ([`ChatService::show_branch`], [`ChatService::switch_version`]) never
//!   touches a file, and is refused while a reply is being written in the chat.
//! - **Leaving a branch** ends what was allowed in the conversation: "Allow for this chat" and
//!   Bypass. A branch gets back the stricter mode or profile its last reply ran with (one written
//!   without workspace tools is Chat Only again); nothing here ever makes either wider.
//! - **Undo** ([`OtherChange`]): a change stays while a later change of another branch line
//!   builds on the same path.
//! - **Replay** ([`ChatService::replay`]) only reads: the saved reply and its Undo records.

use super::{ChatService, NOT_FOUND, REPLY_GONE, check_chat_id, message_json, store_error};
use crate::dev::checkpoints::{Step, Task};
use crate::dev::edits;
use crate::dev::tools::js_slice;
use crate::permissions::mode::Mode;
use crate::permissions::model::{Capability, ProfileId};
use observatory_chats::{Chat, JsonValue, Message, is_valid_message_id};
use serde_json::{Value, json};
use std::collections::HashMap;

/// How much of a message a row of the tree shows.
const PREVIEW_CHARS: usize = 80;
/// Replies of other branches listed with their files (each one is checked against the disk).
const MAX_LISTED: usize = 50;

/// A change the reply made, as its saved step says.
struct SavedChange {
    path: String,
    to: Option<String>,
    kind: String,
    undone: bool,
}

/// The changes of `m` that were made (not the denied or failed ones), oldest first.
fn saved_changes(m: &Message) -> Vec<SavedChange> {
    let Some(JsonValue::Array(lookups)) = m.get("lookups") else {
        return Vec::new();
    };
    lookups
        .iter()
        .filter_map(|l| l.as_object()?.get("change")?.as_object())
        .filter(|c| c.get("applied").and_then(JsonValue::as_bool) == Some(true))
        .map(|c| {
            let text = |key: &str| c.get(key).and_then(JsonValue::as_str).map(str::to_owned);
            SavedChange {
                path: text("path").unwrap_or_default(),
                to: text("to"),
                kind: text("kind").unwrap_or_default(),
                undone: c.get("undone").and_then(JsonValue::as_bool) == Some(true),
            }
        })
        .collect()
}

/// How many commands of `m` ran that may have changed files (Observatory's own read-only Git
/// commands can't).
fn commands_run(m: &Message) -> usize {
    let Some(JsonValue::Array(lookups)) = m.get("lookups") else {
        return 0;
    };
    lookups
        .iter()
        .filter_map(JsonValue::as_object)
        .filter(|l| {
            let field = |of: &str, key: &str| {
                l.get(of)
                    .and_then(JsonValue::as_object)
                    .and_then(|o| o.get(key))
                    .cloned()
            };
            let launched = field("command", "launched").and_then(|v| v.as_bool());
            let rule = field("permission", "rule");
            launched == Some(true) && rule.as_ref().and_then(JsonValue::as_str) != Some("safeGit")
        })
        .count()
}

/// How many plug-in calls of `m` ran that may have changed files (D20): every one you did not
/// mark as only reading or using the network. Observatory can't see what a plug-in changes.
fn plugin_calls_run(m: &Message) -> usize {
    m.get("lookups")
        .and_then(JsonValue::as_array)
        .into_iter()
        .flatten()
        .filter_map(|l| l.as_object()?.get("plugin")?.as_object())
        .filter(|p| {
            p.get("outcome").is_some()
                && !matches!(
                    p.get("kind").and_then(JsonValue::as_str),
                    Some("read" | "network")
                )
        })
        .count()
}

/// The start of a message on one line.
fn preview(m: &Message) -> String {
    let words: Vec<&str> = m.content().split_whitespace().take(PREVIEW_CHARS).collect();
    let line = words.join(" ");
    let cut = js_slice(&line, PREVIEW_CHARS);
    if cut.len() < line.len() {
        format!("{cut}…")
    } else {
        cut
    }
}

/// Changes still on disk that a reply of another branch line made.
pub(super) struct OtherChange {
    /// When it was made (`toISOString()` format, so the texts compare in time order).
    at: String,
    paths: Vec<String>,
    /// Its Undo record is gone, so it can't be undone first.
    gone: bool,
}

impl OtherChange {
    /// Why undoing `step` would lose this change; `None` when it would not.
    pub(super) fn keeps(&self, step: &Step) -> Option<String> {
        // An older change is what `step` was made on top of: undoing `step` brings it back.
        if self.at < step.at {
            return None;
        }
        let mine = [Some(step.path.as_str()), step.to.as_deref()];
        let path = mine
            .into_iter()
            .flatten()
            .find(|p| self.paths.iter().any(|q| edits::paths_overlap(p, q)))?;
        let then = if self.gone {
            "That reply's Undo record is gone, so this one can't be undone safely."
        } else {
            "Undo that reply's changes first."
        };
        Some(format!(
            "{path} was changed later in another version of this chat, so undoing this would lose that work. {then}"
        ))
    }
}

/// A reply that changed files, with its Undo record as read (`Ok(None)`: gone).
struct RecordedReply {
    id: String,
    at: String,
    changes: Vec<SavedChange>,
    record: Result<Option<Task>, String>,
}

/// What a chat's replies changed, in every branch ([`ChatService::recorded`]). The messages and the
/// Undo records are read once, however many replies are then asked about.
pub(super) struct Recorded {
    parents: HashMap<String, Option<String>>,
    hidden: Vec<Message>,
    replies: Vec<RecordedReply>,
}

impl Recorded {
    /// The changes still on disk that replies *outside* the line of `message_id` made. Empty for
    /// a reply the chat doesn't have (nothing says which branch it was in; the checks on the disk
    /// still apply).
    pub(super) fn other_changes(&self, message_id: &str) -> Vec<OtherChange> {
        if self.replies.is_empty() || !self.parents.contains_key(message_id) {
            return Vec::new();
        }
        let line = Chat::line_in(&self.parents, message_id);
        let mut out = Vec::new();
        for r in self.replies.iter().filter(|r| !line.contains(&r.id)) {
            match &r.record {
                Ok(Some(task)) => {
                    out.extend(
                        task.steps
                            .iter()
                            .filter(|s| !s.undone)
                            .map(|s| OtherChange {
                                at: s.at.clone(),
                                paths: std::iter::once(&s.path).chain(&s.to).cloned().collect(),
                                gone: false,
                            }),
                    );
                }
                // Without its record, what the saved reply says it changed still counts.
                _ => out.extend(r.changes.iter().filter(|c| !c.undone).map(|c| OtherChange {
                    at: r.at.clone(),
                    paths: std::iter::once(&c.path).chain(&c.to).cloned().collect(),
                    gone: true,
                })),
            }
        }
        out
    }
}

impl ChatService {
    /// S6a: shows another version of a message (`message_id`, one of the ids in `versions`). The
    /// conversation shown from that point is kept as a version; nothing is deleted, and the
    /// chat keeps its place in the list (`updatedAt` does not move). Refused while a reply is
    /// being written in the chat, and for a read-only chat. Returns what `chat_get` returns, and
    /// `permissionsNote` when an approval or a mode ended with the old branch (S15).
    pub fn switch_version(&self, chat_id: &str, message_id: &str) -> Result<Value, String> {
        self.show(chat_id, message_id, Chat::switch_version)
    }

    /// S15: [`Self::switch_version`] for a message of any branch, however many choices away.
    pub fn show_branch(&self, chat_id: &str, message_id: &str) -> Result<Value, String> {
        self.show(chat_id, message_id, Chat::show_message)
    }

    fn show(
        &self,
        chat_id: &str,
        message_id: &str,
        change: impl FnOnce(&mut Chat, &str) -> Result<(), String>,
    ) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        if !is_valid_message_id(message_id) {
            return Err("Invalid message id".to_owned());
        }
        // Holds the chat like a reply does, so no turn can start meanwhile.
        let guard = self.claim(chat_id)?;
        let mut problem: Option<String> = None;
        let mut moved = false;
        let chat = self
            .store
            .update_keep_time(chat_id, |c| {
                if let Some(reason) = c.read_only_reason() {
                    problem = Some(reason);
                    return false;
                }
                moved = !c.messages().iter().any(|m| m.id() == message_id);
                match change(c, message_id) {
                    Ok(()) => moved,
                    Err(e) => {
                        problem = Some(e);
                        false
                    }
                }
            })
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        if let Some(problem) = problem {
            return Err(problem);
        }
        let note = moved.then(|| self.leave_branch(&chat, true)).flatten();
        drop(guard);
        let mut reply = self.get_reply(chat_id, Some(&chat));
        if let Some(note) = note {
            reply["permissionsNote"] = Value::from(note);
        }
        Ok(reply)
    }

    /// The conversation shown in `chat` just changed to another branch: ends "Allow for this chat"
    /// and Bypass, and with `restore` (an existing branch is shown again) goes back to what its
    /// last reply ran with ([`last_access`]) where that is stricter. Returns what ended, for the
    /// page.
    /// Call it with the chat claimed, before anything runs in the new branch.
    pub(super) fn leave_branch(&self, chat: &Chat, restore: bool) -> Option<String> {
        let (approvals, bypass) = self.permissions.leave_branch(chat.id());
        let mut parts: Vec<String> = Vec::new();
        if approvals {
            parts.push(
                "What you allowed for this chat was allowed in the other version, so you will be asked again."
                    .to_owned(),
            );
        }
        if bypass {
            parts.push("Bypass permissions ended with the other version.".to_owned());
        }
        if restore {
            let (mode, tools) = last_access(chat);
            let mut lowered = false;
            let mut chat_only = false;
            let saved = self.settings.update(|s| {
                if !tools {
                    let (profile, _) = self.permissions.profile_for(Some(chat.id()), s);
                    chat_only = profile.grants_capability(Capability::Read)
                        && self
                            .permissions
                            .lower_profile(Some(chat.id()), ProfileId::ChatOnly, s)
                            .is_ok();
                }
                if mode.is_stricter_than(Mode::for_chat(s, chat.id())) {
                    mode.save_chat(s, chat.id());
                    lowered = true;
                }
            });
            if chat_only {
                parts.push(
                    "This version's last reply had no workspace tools, so the chat is Chat Only again."
                        .to_owned(),
                );
            }
            if saved.is_err() {
                parts.push(format!(
                    "The permission mode should be {} in this version, but that could not be saved. Check the mode and what the model may use before you send.",
                    mode.label()
                ));
            } else if lowered {
                parts.push(format!(
                    "The permission mode is {} again, to match this version.",
                    mode.label()
                ));
            }
        }
        (!parts.is_empty()).then(|| parts.join(" "))
    }

    /// S15: the chat's branches, parents before children: `{ rows: [{ id, parent, depth, index,
    /// count, shown, role, text, at, messages, changes }] }`. `messages` is how many the row
    /// has and `changes` how many file changes of its replies are not undone. With `full` (the
    /// Markdown export), `content` has the row's messages. Reads only the chat file.
    pub fn branches(&self, chat_id: &str, full: bool) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        let chat = self
            .store
            .get(chat_id)
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        let hidden = chat.branch_messages();
        let by_id: HashMap<&str, &Message> = hidden
            .iter()
            .chain(chat.messages())
            .map(|m| (m.id(), m))
            .collect();
        let rows: Vec<Value> = chat
            .branch_tree()
            .iter()
            .filter_map(|r| {
                let messages: Vec<&Message> = r
                    .ids
                    .iter()
                    .filter_map(|id| by_id.get(id.as_str()).copied())
                    .collect();
                let first = messages.first()?;
                let changes = messages
                    .iter()
                    .flat_map(|m| saved_changes(m))
                    .filter(|c| !c.undone)
                    .count();
                let mut row = json!({
                    "id": first.id(),
                    "parent": r.parent,
                    "depth": r.depth,
                    "index": r.index,
                    "count": r.count,
                    "shown": r.shown,
                    "role": first.role(),
                    "text": preview(first),
                    "at": first.created_at(),
                    "messages": messages.len(),
                    "changes": changes,
                });
                if full {
                    row["content"] = messages.iter().map(|m| message_json(m)).collect();
                }
                Some(row)
            })
            .collect();
        Ok(json!({ "rows": rows }))
    }

    /// The chat's changes with their Undo records, each record read once.
    pub(super) fn recorded(&self, chat: &Chat) -> Recorded {
        let hidden = chat.branch_messages();
        let replies = if hidden.is_empty() {
            Vec::new() // one line: nothing is outside it
        } else {
            chat.messages()
                .iter()
                .chain(&hidden)
                .filter_map(|m| {
                    let changes = saved_changes(m);
                    (!changes.is_empty()).then(|| RecordedReply {
                        id: m.id().to_owned(),
                        at: m.created_at().to_owned(),
                        changes,
                        record: self.checkpoints.task(m.id()),
                    })
                })
                .collect()
        };
        Recorded {
            parents: chat.parents(),
            hidden,
            replies,
        }
    }

    /// S15: what on disk may come from a branch that is not shown: `{ replies: [{ messageId,
    /// question, at, files: [{ path, to, kind }], canUndo, reason }], more, commands,
    /// pluginCalls, commandReplies }`, the newest reply first. `canUndo` is worked out without changing anything; `reason` says why
    /// not. `commands` and `pluginCalls` count the commands and the plug-in calls (that may change
    /// files) those branches ran, whose changes no Undo record covers, and
    /// `commandReplies` are the replies that ran them.
    pub fn branch_files(&self, chat_id: &str) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        let chat = self
            .store
            .get(chat_id)
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        let recorded = self.recorded(&chat);
        let settings = self.settings.get().ok();
        let folders = self
            .permissions
            .state_for(Some(chat_id), settings.as_ref())
            .workspace;
        let by_id: HashMap<&str, &RecordedReply> = recorded
            .replies
            .iter()
            .map(|r| (r.id.as_str(), r))
            .collect();
        let mut commands = 0;
        let mut plugin_calls = 0;
        let mut command_replies: Vec<&str> = Vec::new();
        let mut found: Vec<(&Message, &RecordedReply, Vec<Value>)> = Vec::new();
        for m in &recorded.hidden {
            let (ran, called) = (commands_run(m), plugin_calls_run(m));
            if ran + called > 0 {
                commands += ran;
                plugin_calls += called;
                command_replies.push(m.id());
            }
            let Some(reply) = by_id.get(m.id()).copied() else {
                continue;
            };
            let files: Vec<Value> = match &reply.record {
                Ok(Some(task)) => task
                    .steps
                    .iter()
                    .filter(|s| !s.undone)
                    .map(|s| json!({ "path": s.path, "to": s.to, "kind": s.kind.id() }))
                    .collect(),
                _ => reply
                    .changes
                    .iter()
                    .filter(|c| !c.undone)
                    .map(|c| json!({ "path": c.path, "to": c.to, "kind": c.kind }))
                    .collect(),
            };
            if !files.is_empty() {
                found.push((m, reply, files));
            }
        }
        found.sort_by(|a, b| b.0.created_at().cmp(a.0.created_at()));
        let more = found.len().saturating_sub(MAX_LISTED);
        found.truncate(MAX_LISTED);
        let messages: HashMap<&str, &Message> = recorded
            .hidden
            .iter()
            .chain(chat.messages())
            .map(|m| (m.id(), m))
            .collect();
        let replies: Vec<Value> = found
            .into_iter()
            .map(|(m, reply, files)| {
                let others = recorded.other_changes(m.id());
                let tried = reply.record.as_ref().map_err(Clone::clone).and_then(|t| {
                    edits::undo_record(
                        &self.checkpoints,
                        &folders,
                        chat_id,
                        m.id(),
                        t.as_ref(),
                        None,
                        &|s| others.iter().find_map(|o| o.keeps(s)),
                        true,
                    )
                });
                let reason = match tried {
                    Ok(report) => report.refused.into_iter().next().map(|(_, why)| why),
                    Err(e) => Some(e),
                };
                let question = recorded
                    .parents
                    .get(m.id())
                    .and_then(|parent| messages.get(parent.as_deref()?))
                    .map(|q| preview(q));
                json!({
                    "messageId": m.id(),
                    "question": question,
                    "at": m.created_at(),
                    "files": files,
                    "canUndo": reason.is_none(),
                    "reason": reason,
                })
            })
            .collect();
        Ok(json!({
            "replies": replies,
            "more": more,
            "commands": commands,
            "pluginCalls": plugin_calls,
            "commandReplies": command_replies,
        }))
    }

    /// S15: what replay needs of one reply, shown or not: `{ message, undo: { state, steps,
    /// error } }`. `state` is `none` (the reply changed no files), `ok`, or `gone` / `damaged`
    /// when its Undo record can't be read. Reads only; nothing is run or changed.
    pub fn replay(&self, chat_id: &str, message_id: &str) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        if !is_valid_message_id(message_id) {
            return Err("Invalid message id".to_owned());
        }
        let chat = self
            .store
            .get(chat_id)
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        let hidden = chat.branch_messages();
        let message = chat
            .messages()
            .iter()
            .chain(&hidden)
            .find(|m| m.id() == message_id && m.role() == "assistant")
            .ok_or_else(|| REPLY_GONE.to_owned())?;
        let changed = !saved_changes(message).is_empty();
        let mut undo = json!({ "state": "none", "steps": [] });
        match self.checkpoints.task(message_id) {
            Ok(Some(task)) if task.chat == chat_id => {
                undo["state"] = json!("ok");
                undo["steps"] = task.steps.iter().map(|s| s.to_json(message_id)).collect();
            }
            Ok(_) if changed => undo["state"] = json!("gone"),
            Ok(_) => {}
            Err(e) => {
                undo["state"] = json!("damaged");
                undo["error"] = json!(e);
            }
        }
        Ok(json!({ "message": message_json(message), "undo": undo }))
    }
}

/// What the last reply shown ran with: its permission mode, and whether it had workspace tools.
/// Only that reply counts: an older one says nothing about how the conversation went on. A reply
/// that doesn't name its mode counts as Manual. With no reply there is nothing to go back to
/// but Manual, and no sign that the tools were off.
fn last_access(chat: &Chat) -> (Mode, bool) {
    let last = chat
        .messages()
        .iter()
        .rev()
        .find(|m| m.role() == "assistant");
    let Some(reply) = last else {
        return (Mode::Manual, true);
    };
    let agent = reply.get("agent").and_then(JsonValue::as_object);
    let mode = agent
        .and_then(|a| a.get("mode")?.as_str().and_then(Mode::parse))
        .unwrap_or(Mode::Manual);
    let tools =
        agent.is_some() || reply.get("mode").and_then(JsonValue::as_str) == Some("developer");
    (mode, tools)
}
