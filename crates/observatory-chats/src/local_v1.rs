//! The LOCAL v1 compatibility layer (owner decision D12).
//!
//! Observatory keeps the owner's LOCAL app (`server/storage/*.js`, format version 1) able to
//! read its chats, settings and uploads. Everything that ties a *file* to that format lives
//! here: how bytes become text, which format versions this build understands, and how a value
//! is written back (`JSON.stringify(value, null, 2)`, no trailing newline). The stores
//! (`store.rs`, `settings.rs`, `uploads.rs`) only call these functions, so a later
//! Observatory-only format can be added beside this one without touching the stores' logic.
//!
//! The rules:
//! - **Byte for byte.** A file LOCAL wrote is decoded and encoded back to the same bytes
//!   (unknown keys keep their places; see `JsonValue`).
//! - **Unknown fields survive.** Nothing in this layer drops a key it does not know.
//! - **Newer files are never rewritten.** A file whose `version` is above the one this build
//!   understands (or not a whole number) is read for display only: [`check_version`] says so
//!   and the stores refuse to save it.
//! - **A leading UTF-8 byte-order mark is accepted** (Windows PowerShell 5.1 and older
//!   Notepad write one). It is not written back: LOCAL never writes one.
//!
//! Observatory's own additions stay additive keys inside v1 (`pinned`, a reply's `request`,
//! `askBeforeLookup`, `interface`); LOCAL keeps keys it does not know.

use crate::chat::Chat;
use crate::json::JsonValue;
use std::borrow::Cow;

/// The chat file format this build reads and writes (LOCAL's `version: 1`).
pub const CHAT_VERSION: u64 = 1;
/// The settings file format this build reads and writes.
pub const SETTINGS_VERSION: u64 = 1;
/// The upload description format this build reads and writes.
pub const UPLOAD_VERSION: u64 = 1;

/// The UTF-8 byte-order mark.
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// A file's bytes as text, as LOCAL's `readFile(..., 'utf8')` gives them: bad byte sequences
/// become U+FFFD. A leading byte-order mark is dropped.
pub fn file_text(bytes: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(bytes.strip_prefix(BOM).unwrap_or(bytes))
}

/// Whether a stored `version` is one this build may rewrite.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionCheck {
    /// The version this build writes, an older one, or none (LOCAL always writes one; a file
    /// without one is treated as v1).
    Known,
    /// A newer or unreadable version: show it, never save over it. The text says why.
    ReadOnly(String),
}

/// Checks a top-level `version` against `known`. `what` names the file in the reason
/// ("chat", "settings file").
pub fn check_version(version: Option<&JsonValue>, known: u64, what: &str) -> VersionCheck {
    match version {
        None | Some(JsonValue::Null) => VersionCheck::Known,
        Some(v) => match v.as_u64() {
            Some(n) if n <= known => VersionCheck::Known,
            Some(n) => VersionCheck::ReadOnly(format!(
                "This {what} was saved by a newer version of Observatory (format {n}; this version understands format {known}), so it is open read-only and nothing in it is changed."
            )),
            None => VersionCheck::ReadOnly(format!(
                "This {what} has a format version this version of Observatory does not understand, so it is open read-only and nothing in it is changed."
            )),
        },
    }
}

/// Reads a chat file. The error says, in plain words, what is wrong.
pub fn decode_chat(bytes: &[u8]) -> Result<Chat, String> {
    Chat::parse(&file_text(bytes))
}

/// The exact file text LOCAL would write for `chat`.
pub fn encode_chat(chat: &Chat) -> String {
    chat.to_value().to_pretty_string()
}

/// Whether `chat` may be saved over by this build.
pub fn chat_version(chat: &Chat) -> VersionCheck {
    check_version(chat.get("version"), CHAT_VERSION, "chat")
}

/// Reads a JSON file (settings, an upload description). `Err` when it is not JSON.
pub fn decode_json(bytes: &[u8]) -> Result<JsonValue, String> {
    JsonValue::parse(&file_text(bytes)).map_err(|e| e.to_string())
}

/// The exact file text LOCAL would write for `value`.
pub fn encode_json(value: &JsonValue) -> String {
    value.to_pretty_string()
}

#[cfg(test)]
#[path = "local_v1_tests.rs"]
mod tests;
