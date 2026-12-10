//! The trash (S3, owner decision D10): a deleted chat is kept for 30 days with its attachments,
//! then removed at start-up.
//!
//! Each deleted chat is one folder, `<data>/trash/<entry id>/`:
//! - `entry.json`: `{ format: "observatory-trash", version: 1, chatId, title, deletedAt,
//!   messages, uploads: [id] }`;
//! - `uploads/`: the files sent in that chat (data file and description, as in `uploads/`);
//! - `chat.json`: the chat file, byte for byte.
//!
//! **Order and crashes.** Deleting writes `entry.json`, moves the chat's uploads (each data file
//! before its description), then moves the chat file last. Restoring moves the uploads back
//! (descriptions first) and the chat file, then removes the folder. All moves are renames inside
//! the data folder. An entry without `chat.json` is therefore always unfinished: at start-up its
//! uploads are moved back and the entry removed ([`Trash::recover`]). Nothing is ever deleted
//! early, and an attachment never ends up in neither place.
//!
//! **Never overwriting.** A chat is restored only if no chat with its id is here (one may have
//! come back from a backup or an import meanwhile); otherwise the restore is refused with the
//! reason and the entry stays. Uploads already here with the same bytes count as back.
//!
//! All changes hold the trash lock; a backup holds it for its whole run ([`Trash::hold`]), so a
//! chat never moves into or out of the trash mid-backup.

use crate::win_fs::is_link;
use observatory_chats::{
    ChatStore, UploadStore, is_valid_chat_id, local_v1, new_chat_id, now_iso, parse_iso_ms,
    write_atomic,
};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// How long a deleted chat is kept.
pub const RETENTION_DAYS: i64 = 30;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
pub const FORMAT: &str = "observatory-trash";
/// The typed confirmation for "Empty trash".
pub const EMPTY_CONFIRM: &str = "EMPTY TRASH";

const ENTRY: &str = "entry.json";
const CHAT: &str = "chat.json";
const UPLOADS: &str = "uploads";

pub const CHAT_EXISTS: &str = "A chat with the same id is already in your chat list (it may have come back from a backup or an import), so this one was not restored. Nothing was overwritten; it stays in the trash.";

/// One chat in the trash, for the page.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub chat_id: String,
    pub title: String,
    pub deleted_at: String,
    pub days_left: i64,
    pub messages: u64,
    pub uploads: u64,
    pub bytes: u64,
}

#[derive(Debug)]
pub struct Trash {
    dir: PathBuf,
    lock: Mutex<()>,
}

fn now_ms() -> i64 {
    parse_iso_ms(&now_iso()).unwrap_or(0)
}

fn folder_bytes(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            if let Ok(m) = fs::symlink_metadata(e.path()) {
                if m.is_dir() && !is_link(&m) {
                    stack.push(e.path());
                } else if m.is_file() {
                    total += m.len();
                }
            }
        }
    }
    total
}

impl Trash {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            lock: Mutex::new(()),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Holds the trash lock (a backup holds it for its whole run).
    pub fn hold(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The folder of entry `id` (checked as 24 hex first, so it never leaves the trash).
    fn entry_dir(&self, id: &str) -> Result<PathBuf, String> {
        if !is_valid_chat_id(id) {
            return Err("That is not a trash item".to_owned());
        }
        let dir = self.dir.join(id);
        match fs::symlink_metadata(&dir) {
            Ok(m) if m.is_dir() && !is_link(&m) => Ok(dir),
            _ => Err("That chat is no longer in the trash".to_owned()),
        }
    }

    /// Moves a chat and the files sent in it into the trash. `Ok(false)` if there was no such
    /// chat. The caller has stopped its reply first.
    pub fn move_chat(
        &self,
        chats: &ChatStore,
        uploads: &UploadStore,
        chat_id: &str,
    ) -> Result<bool, String> {
        let _guard = self.hold();
        self.move_locked(chats, uploads, chat_id, &now_iso())
    }

    fn move_locked(
        &self,
        chats: &ChatStore,
        uploads: &UploadStore,
        chat_id: &str,
        at: &str,
    ) -> Result<bool, String> {
        let (title, messages) = match chats.get(chat_id) {
            Ok(Some(chat)) => (chat.title().to_owned(), chat.messages().len() as u64),
            Ok(None) => return Ok(false),
            Err(_) => ("(unreadable chat)".to_owned(), 0),
        };
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("Could not create the trash folder ({e})"))?;
        let entry_id = loop {
            let id = new_chat_id();
            if fs::symlink_metadata(self.dir.join(&id)).is_err() {
                break id;
            }
        };
        let dir = self.dir.join(&entry_id);
        fs::create_dir(&dir).map_err(|e| format!("Could not create a trash entry ({e})"))?;
        let mut entry = json!({ "format": FORMAT, "version": 1, "chatId": chat_id, "title": title,
            "deletedAt": at, "messages": messages, "uploads": [] });
        let write_entry = |entry: &Value| {
            write_atomic(
                &dir.join(ENTRY),
                serde_json::to_string_pretty(entry)
                    .unwrap_or_default()
                    .as_bytes(),
            )
            .map_err(|e| e.to_string())
        };
        write_entry(&entry)?;
        let moved = match uploads.take_for_chat(chat_id, &dir.join(UPLOADS)) {
            Ok(m) => m,
            Err(e) => {
                let _ = self.undo_entry(uploads, &dir);
                return Err(format!(
                    "Could not move the chat's files to the trash ({e})"
                ));
            }
        };
        entry["uploads"] = json!(moved);
        let moved_chat = write_entry(&entry).and_then(|()| {
            chats
                .move_out(chat_id, &dir.join(CHAT))
                .map_err(|e| e.to_string())
        });
        match moved_chat {
            Ok(true) => Ok(true),
            Ok(false) => {
                self.undo_entry(uploads, &dir)?;
                Ok(false)
            }
            Err(e) => {
                let _ = self.undo_entry(uploads, &dir);
                Err(format!("Could not move the chat to the trash ({e})"))
            }
        }
    }

    /// Puts an unfinished entry's uploads back and removes the entry.
    fn undo_entry(&self, uploads: &UploadStore, dir: &Path) -> Result<(), String> {
        uploads
            .put_back(&dir.join(UPLOADS))
            .map_err(|e| format!("Could not move files back from the trash ({e})"))?;
        fs::remove_dir_all(dir).map_err(|e| e.to_string())
    }

    fn read_entry(dir: &Path) -> Option<Value> {
        let bytes = fs::read(dir.join(ENTRY)).ok()?;
        let v: Value = serde_json::from_slice(local_v1::file_text(&bytes).as_bytes()).ok()?;
        (v["format"] == FORMAT).then_some(v)
    }

    /// Entry folders (by id), finished or not.
    fn entry_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_dir() && !is_link(&m)))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| is_valid_chat_id(n))
            .collect();
        ids.sort();
        ids
    }

    /// Every chat in the trash, most recently deleted first, with the days it has left.
    pub fn list(&self) -> Vec<Item> {
        self.list_at(now_ms())
    }

    pub fn list_at(&self, now: i64) -> Vec<Item> {
        let _guard = self.hold();
        let mut items: Vec<Item> = self
            .entry_ids()
            .into_iter()
            .filter_map(|id| {
                let dir = self.dir.join(&id);
                if !dir.join(CHAT).exists() {
                    return None;
                }
                let v = Self::read_entry(&dir)?;
                let deleted_at = v["deletedAt"].as_str().unwrap_or_default().to_owned();
                let left_ms =
                    parse_iso_ms(&deleted_at).map_or(0, |t| t + RETENTION_DAYS * DAY_MS - now);
                Some(Item {
                    chat_id: v["chatId"].as_str().unwrap_or_default().to_owned(),
                    title: v["title"].as_str().unwrap_or("(untitled)").to_owned(),
                    days_left: if left_ms <= 0 {
                        0
                    } else {
                        (left_ms + DAY_MS - 1) / DAY_MS
                    },
                    messages: v["messages"].as_u64().unwrap_or(0),
                    uploads: v["uploads"].as_array().map_or(0, |a| a.len() as u64),
                    bytes: folder_bytes(&dir),
                    deleted_at,
                    id,
                })
            })
            .collect();
        items.sort_by(|a, b| b.deleted_at.cmp(&a.deleted_at).then(a.id.cmp(&b.id)));
        items
    }

    /// Restores one chat and its files. Refused (the entry stays) when a chat with its id is
    /// already here, or one of its files would replace a different one.
    pub fn restore(
        &self,
        chats: &ChatStore,
        uploads: &UploadStore,
        id: &str,
    ) -> Result<String, String> {
        let _guard = self.hold();
        self.restore_locked(chats, uploads, id)
    }

    fn restore_locked(
        &self,
        chats: &ChatStore,
        uploads: &UploadStore,
        id: &str,
    ) -> Result<String, String> {
        let dir = self.entry_dir(id)?;
        let v =
            Self::read_entry(&dir).ok_or("This trash item is damaged, so it can't be restored")?;
        let chat_id = v["chatId"]
            .as_str()
            .filter(|c| is_valid_chat_id(c))
            .ok_or("This trash item is damaged, so it can't be restored")?;
        if chats.get(chat_id).ok().flatten().is_some()
            || chats
                .ids()
                .is_ok_and(|ids| ids.iter().any(|i| i == chat_id))
        {
            return Err(CHAT_EXISTS.to_owned());
        }
        uploads.put_back(&dir.join(UPLOADS)).map_err(|e| {
            if e.to_string().contains("already here") {
                "One of this chat's files would replace a different file with the same name, so it was not restored. Nothing was overwritten; it stays in the trash.".to_owned()
            } else {
                format!("Could not move the chat's files back ({e})")
            }
        })?;
        chats.move_in(chat_id, &dir.join(CHAT)).map_err(|e| {
            if e.to_string().contains("already here") {
                CHAT_EXISTS.to_owned()
            } else {
                format!("Could not restore the chat ({e})")
            }
        })?;
        fs::remove_dir_all(&dir).map_err(|e| {
            format!("The chat is back, but its trash folder could not be removed ({e})")
        })?;
        Ok(chat_id.to_owned())
    }

    /// Deletes one entry for good.
    pub fn delete(&self, id: &str) -> Result<(), String> {
        let _guard = self.hold();
        let dir = self.entry_dir(id)?;
        fs::remove_dir_all(&dir).map_err(|e| format!("Could not delete it ({e})"))
    }

    /// Restores every chat that can be; returns (restored ids, refusals as "title: reason").
    pub fn restore_all(
        &self,
        chats: &ChatStore,
        uploads: &UploadStore,
    ) -> (Vec<String>, Vec<String>) {
        let items = self.list();
        let _guard = self.hold();
        let mut done = Vec::new();
        let mut refused = Vec::new();
        for item in items {
            match self.restore_locked(chats, uploads, &item.id) {
                Ok(id) => done.push(id),
                Err(e) => refused.push(format!("{}: {e}", item.title)),
            }
        }
        (done, refused)
    }

    /// Deletes everything in the trash (`confirm` must be [`EMPTY_CONFIRM`]). Returns how many.
    pub fn empty(&self, confirm: &str) -> Result<usize, String> {
        if confirm != EMPTY_CONFIRM {
            return Err("Confirmation text missing".to_owned());
        }
        let _guard = self.hold();
        let mut n = 0;
        for id in self.entry_ids() {
            fs::remove_dir_all(self.dir.join(&id))
                .map_err(|e| format!("Could not empty the trash ({e})"))?;
            n += 1;
        }
        Ok(n)
    }

    /// At start-up: finishes or undoes entries a crash left half made (no `chat.json`: the
    /// files go back), then removes entries older than 30 days. Returns (recovered, purged).
    pub fn recover_and_purge(&self, uploads: &UploadStore) -> (usize, usize) {
        self.recover_and_purge_at(uploads, now_ms())
    }

    pub fn recover_and_purge_at(&self, uploads: &UploadStore, now: i64) -> (usize, usize) {
        let _guard = self.hold();
        let mut recovered = 0;
        let mut purged = 0;
        for id in self.entry_ids() {
            let dir = self.dir.join(&id);
            if !dir.join(CHAT).exists() {
                if self.undo_entry(uploads, &dir).is_ok() {
                    recovered += 1;
                }
                continue;
            }
            let expired = Self::read_entry(&dir)
                .and_then(|v| parse_iso_ms(v["deletedAt"].as_str()?))
                .is_some_and(|t| now - t >= RETENTION_DAYS * DAY_MS);
            if expired && fs::remove_dir_all(&dir).is_ok() {
                purged += 1;
            }
        }
        (recovered, purged)
    }

    /// Moves several chats into the trash (Delete all), each in its own entry.
    pub fn move_all(&self, chats: &ChatStore, uploads: &UploadStore) -> Result<usize, String> {
        let _guard = self.hold();
        let at = now_iso();
        let mut n = 0;
        for id in chats.ids().map_err(|e| e.to_string())? {
            if self.move_locked(chats, uploads, &id, &at)? {
                n += 1;
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
#[path = "trash_tests.rs"]
mod tests;
