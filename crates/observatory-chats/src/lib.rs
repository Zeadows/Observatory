//! Chat storage on disk, in exactly the format of the owner's LOCAL app
//! (`server/storage/chats.js`, format version 1), so both apps can read each other's chats.
//!
//! - [`ChatStore`]: one `<data>/chats/<id>.json` file per chat; create, get, list (newest
//!   first, damaged files skipped), search (title or message text, with a snippet), rename,
//!   delete, append and change messages, and [`ChatStore::import_from`] to copy chats in from
//!   a LOCAL `chats` folder without touching it.
//! - [`Chat`] and [`Message`]: typed accessors over the stored JSON. Fields this crate does not
//!   know survive a load, change and save in their original places.
//! - [`SettingsStore`] and [`Settings`]: `<data>/settings.json` in LOCAL's settings format
//!   (`server/storage/settings.js`), cleaned on read as LOCAL does; see the `settings` module.
//! - [`UploadStore`]: attached files in `<data>/uploads` in LOCAL's layout (`uploads.js`), with
//!   LOCAL's file reading rules ([`detect_format`], [`image_size`], [`decode_text`],
//!   [`limit_text`]) and limits; [`base64`] encodes and decodes their bytes;
//!   [`UploadStore::import_from`] copies them in from a LOCAL `uploads` folder.
//! - [`JsonValue`]: ordered JSON that writes exactly as `JSON.stringify(value, null, 2)`, so a
//!   file LOCAL wrote is saved back byte for byte apart from what was changed.
//!
//! - [`local_v1`]: the LOCAL v1 compatibility layer (decode, encode, the version guard). The
//!   stores read and write files only through it (owner decision D12).
//!
//! # Safety on disk
//! Chat ids must match `^[a-f0-9]{24}$` before any path is built, so a file name can never
//! leave the folder. Every save writes a temporary file, flushes it to the disk and renames it
//! over the chat (retrying briefly when Windows has the file locked), and writes to one chat
//! are serialised. [`sweep_temp_files`] removes temporary files a crash left behind. A file
//! from a newer version is never saved over ([`ChatError::ReadOnly`]).
//!
//! The `fault-injection` feature (tests only) adds [`fault`], which makes writes in a chosen
//! folder fail or "crash" before the rename.
//!
//! Depends only on `serde` and `serde_json`.

pub mod base64;
mod branches;
mod chat;
mod error;
#[cfg(any(test, feature = "fault-injection"))]
pub mod fault;
mod ids;
mod index;
mod json;
pub mod local_v1;
mod settings;
mod store;
mod uploads;

pub use branches::{BRANCHES, BRANCHES_DAMAGED, VERSIONS_SET_ASIDE, VERSIONS_UNREADABLE, Versions};
pub use chat::{AssistantReply, Chat, ChatSummary, Message};
pub use error::{ChatError, Result};
pub use ids::{
    default_title, is_valid_chat_id, is_valid_message_id, iso_timestamp, new_chat_id,
    new_message_id, now_iso, parse_iso_ms,
};
pub use index::{INDEX_FILE, INDEX_VERSION, IndexHealth};
pub use json::{JsonObject, JsonValue};
pub use settings::{
    APPEARANCE, ASK_BEFORE_LOOKUP, BACKUP_REMINDER, BACKUP_REMINDERS, DEFAULT_MODEL, INTERFACE,
    INTERFACE_CHOICES, INTERFACE_SWITCHES, LAST_BACKUP_AT, LOCAL_AI, LOCAL_AI_DEFAULTS,
    MONITOR_WINDOW, ModelPrefs, SETTINGS_KEYS, SETUP, SETUP_CHOICES, SETUP_SKIP, SETUP_STEPS,
    Settings, SettingsFileState, SettingsStore, UPDATE_MODES, UPDATES,
};
pub use store::{
    ChatStore, DamagedChat, ImportReport, MAX_CHAT_FILE_BYTES, SkippedFile, is_temp_name,
    sweep_temp_files, write_atomic,
};
pub use uploads::{
    Format, MAX_ATTACHMENT_TEXT_CHARS, MAX_ATTACHMENTS_PER_MESSAGE, MAX_PDF_PAGES,
    MAX_UPLOAD_BYTES, NewUpload, PDF_TIMEOUT_MS, SentMark, UNSENT_MAX_AGE_MS, Upload,
    UploadCandidate, UploadImportReport, UploadStore, decode_text, detect_format, image_size,
    is_upload_id, limit_text,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod durability_tests;

#[cfg(test)]
mod s3_tests;

#[cfg(test)]
mod index_tests;
