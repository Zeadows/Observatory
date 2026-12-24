//! Chat-list extras beyond LOCAL's routes: pin a chat, export it, delete every chat (LOCAL's
//! `POST /api/chats/delete-all`), and rebuild a reply's request bodies for "What was sent".
//!
//! - **Pin** stores Observatory's own `pinned: true` in the chat file (removed again on unpin).
//!   LOCAL keeps keys it does not know, so a pinned chat stays readable there. Pinning keeps
//!   `updatedAt`, so it never moves a chat in time.
//! - **Export** writes into `<app data dir>/exports/` by default, or (S3, D13) into a folder the
//!   owner picks in the system folder dialog, opened from Rust (the page never sends a path; the
//!   folder is checked by `data::picker::check_chosen`). The name is made here from the title
//!   and the time, and a file is never overwritten. JSON is the chat file byte for byte;
//!   Markdown is the text the page formats (`chat/exportfmt.js`).
//! - **Delete all** wants LOCAL's confirmation text and refuses while a reply is running. Since
//!   S3 every chat goes into the trash (each with its files), kept for 30 days.

use super::{ChatService, NOT_FOUND, SummaryDto, check_chat_id, lock, store_error, summary_of};
use crate::chat::request_body;
use observatory_chats::{is_valid_message_id, now_iso, write_atomic};
use serde_json::{Value, json};
use std::path::PathBuf;

/// LOCAL's confirmation text for deleting every chat.
pub const DELETE_ALL_CONFIRM: &str = "DELETE ALL";
/// The largest Markdown export the page may hand over.
pub const MAX_EXPORT_BYTES: usize = 20 * 1024 * 1024;

/// A safe file name: the title in lower-case ASCII letters, digits and dashes (at most 40),
/// then the UTC time, then the extension. `chat` when nothing of the title is left.
pub fn export_name(title: &str, iso_time: &str, ext: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= 40 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    let slug = if slug.is_empty() { "chat" } else { slug };
    // 2026-12-09T14:32:05.123Z → 2026-12-09-143205
    let digits: String = iso_time
        .chars()
        .take(19)
        .filter(char::is_ascii_digit)
        .collect();
    let stamp = if digits.len() == 14 {
        format!(
            "{}-{}-{}-{}",
            &digits[..4],
            &digits[4..6],
            &digits[6..8],
            &digits[8..]
        )
    } else {
        "export".to_owned()
    };
    format!("{slug}-{stamp}.{ext}")
}

/// `name` in `folder`, with a number when that is taken.
pub(super) fn free_path(folder: &std::path::Path, name: &str) -> PathBuf {
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, "md"));
    let mut path = folder.join(name);
    let mut n = 2;
    while path.exists() {
        path = folder.join(format!("{stem}-{n}.{ext}"));
        n += 1;
    }
    path
}

impl ChatService {
    /// `<app data dir>/exports`.
    pub fn exports_dir(&self) -> PathBuf {
        self.exports.clone()
    }

    /// Pins or unpins a chat; returns its list row.
    pub fn pin(&self, id: &str, pinned: bool) -> Result<SummaryDto, String> {
        check_chat_id(id)?;
        let chat = self.store.set_pinned(id, pinned).map_err(store_error)?;
        chat.map(|c| summary_of(&c))
            .ok_or_else(|| NOT_FOUND.to_owned())
    }

    /// Saves an export of a chat into the exports folder. `format` is `json` (the chat file
    /// as stored; `text` must be absent) or `markdown` (`text` is the page's Markdown).
    /// Returns `{ path, folder, name, bytes, text? }`; `text` is the JSON for a JSON export.
    #[cfg(test)]
    pub fn export(&self, id: &str, format: &str, text: Option<&str>) -> Result<Value, String> {
        self.export_to(id, format, text, false)
    }

    /// [`Self::export`]; with `choose`, the owner first picks the folder in the system dialog
    /// (starting in the exports folder). Cancelling returns `{ cancelled: true }`.
    pub fn export_to(
        &self,
        id: &str,
        format: &str,
        text: Option<&str>,
        choose: bool,
    ) -> Result<Value, String> {
        use crate::data::picker::{Purpose, check_chosen, title_for};
        check_chat_id(id)?;
        let folder = if choose {
            let picker = self
                .picker
                .as_ref()
                .ok_or("Choosing a folder is not available here")?;
            let exports = self.exports_dir();
            let Some(picked) =
                picker.pick(Purpose::Export, title_for(Purpose::Export), Some(&exports))
            else {
                return Ok(json!({ "cancelled": true }));
            };
            let ok = check_chosen(
                &picked,
                Purpose::Export,
                &self.data_dir,
                &exports,
                &self.backups_dir,
            )?;
            self.chosen.add(&ok);
            ok
        } else {
            self.exports_dir()
        };
        let chat = self
            .store
            .get(id)
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        let (bytes, ext, give_back) = match (format, text) {
            ("json", None) => {
                let bytes = self
                    .store
                    .raw_bytes(id)
                    .map_err(store_error)?
                    .ok_or_else(|| NOT_FOUND.to_owned())?;
                let text = String::from_utf8_lossy(&bytes).into_owned();
                (bytes, "json", Some(text))
            }
            ("json", Some(_)) => {
                return Err("A JSON export is the chat file itself; send no text".to_owned());
            }
            ("markdown", Some(t)) if t.len() <= MAX_EXPORT_BYTES => {
                (t.as_bytes().to_vec(), "md", None)
            }
            ("markdown", Some(_)) => return Err("That export is too big (max 20 MB)".to_owned()),
            ("markdown", None) => return Err("A Markdown export needs its text".to_owned()),
            _ => return Err("Format must be one of: markdown, json".to_owned()),
        };
        std::fs::create_dir_all(&folder)
            .map_err(|e| format!("Could not create the export folder: {e}"))?;
        let base = export_name(chat.title(), &now_iso(), ext);
        let path = free_path(&folder, &base);
        write_atomic(&path, &bytes).map_err(store_error)?;
        Ok(json!({
            "path": path.display().to_string(),
            "folder": folder.display().to_string(),
            "name": path.file_name().map(|n| n.to_string_lossy().into_owned()),
            "bytes": bytes.len(),
            "text": give_back,
        }))
    }

    /// LOCAL's delete-all: every chat and every sent file. Refused while a reply is running.
    pub fn delete_all(&self, confirm: &str) -> Result<Value, String> {
        if confirm != DELETE_ALL_CONFIRM {
            return Err("Confirmation text missing".to_owned());
        }
        if !lock(&self.running).is_empty() {
            return Err("Stop the running reply first".to_owned());
        }
        let deleted = self.trash.move_all(&self.store, &self.uploads)?;
        // S2b: session permissions die with the chats (a restored chat starts from the default).
        self.permissions.forget_all_chats();
        Ok(json!({ "deleted": deleted, "trashed": true }))
    }

    /// Chat files the list had to leave out (S1a, review 02 D5), for Settings › Data:
    /// `{ folder, damagedFolder, files: [{file, reason, bytes, modified}] }`. `folder` is the
    /// chats folder (for Show folder, through `open_folder`'s rules).
    pub fn damaged(&self) -> Result<Value, String> {
        let files = self.store.damaged().map_err(store_error)?;
        Ok(json!({
            "folder": self.store.dir().display().to_string(),
            "damagedFolder": self.store.damaged_dir().display().to_string(),
            "files": files.iter().map(|d| json!({
                "file": d.file,
                "reason": d.reason,
                "bytes": d.bytes,
                "modified": d.modified,
            })).collect::<Vec<_>>(),
        }))
    }

    /// Moves one damaged chat file (a name from [`Self::damaged`]) into `chats/damaged/`.
    /// Nothing is deleted; a file that reads as a chat is refused. Returns where it went.
    pub fn move_aside(&self, file: &str) -> Result<Value, String> {
        let moved = self.store.move_aside(file).map_err(store_error)?;
        Ok(json!({
            "path": moved.display().to_string(),
            "folder": self.store.damaged_dir().display().to_string(),
        }))
    }

    /// The request bodies behind one reply, images replaced by placeholders (see
    /// [`crate::chat::request_body`]).
    pub fn request_body(&self, chat_id: &str, message_id: &str) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        if !is_valid_message_id(message_id) {
            return Err("Invalid message id".to_owned());
        }
        let chat = self
            .store
            .get(chat_id)
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        request_body::rebuild(&chat, message_id, &self.uploads)
    }
}

#[cfg(test)]
mod tests {
    use super::export_name;

    #[test]
    fn export_names_are_safe_and_dated() {
        let t = "2026-12-09T14:32:05.123Z";
        assert_eq!(
            export_name("Lighthouses of Wales!", t, "md"),
            "lighthouses-of-wales-2026-12-09-143205.md"
        );
        assert_eq!(
            export_name("../../etc/passwd", t, "json"),
            "etc-passwd-2026-12-09-143205.json"
        );
        assert_eq!(export_name("日本語", t, "md"), "chat-2026-12-09-143205.md");
        assert_eq!(export_name("CON", t, "md"), "con-2026-12-09-143205.md");
        let long = export_name(&"a".repeat(100), t, "md");
        assert!(long.starts_with(&"a".repeat(40)) && !long.starts_with(&"a".repeat(41)));
    }
}
