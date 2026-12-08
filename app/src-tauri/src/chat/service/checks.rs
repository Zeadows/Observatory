//! Input checks and small text helpers, LOCAL's validation rules (also used by the other
//! services).

use super::MAX_MESSAGE_CHARS;
use observatory_chats::{ChatError, JsonValue, Message, is_valid_chat_id};
use serde_json::Value;

pub(super) fn store_error(e: ChatError) -> String {
    e.to_string()
}

/// JavaScript's `String.length`: UTF-16 units.
pub(crate) fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

pub(crate) fn js_is_blank(s: &str) -> bool {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .is_empty()
}

/// LOCAL's `v.text`: too long, then empty (unless allowed).
pub(crate) fn check_text(
    value: &str,
    name: &str,
    max: usize,
    allow_empty: bool,
) -> Result<(), String> {
    if js_len(value) > max {
        return Err(format!("{name} is too long (max {max} characters)"));
    }
    if !allow_empty && js_is_blank(value) {
        return Err(format!("{name} is empty"));
    }
    Ok(())
}

/// LOCAL's `messageText`: may be empty only when files are attached.
pub(super) fn check_message(value: &str, has_files: bool) -> Result<(), String> {
    if has_files && value.is_empty() {
        return Ok(());
    }
    check_text(value, "Message", MAX_MESSAGE_CHARS, has_files)
}

pub(super) fn check_chat_id(id: &str) -> Result<(), String> {
    if is_valid_chat_id(id) {
        Ok(())
    } else {
        Err("Invalid chat id".to_owned())
    }
}

/// LOCAL's model-name rule: `^[A-Za-z0-9][A-Za-z0-9._\-:/]{0,199}$` and no `..`.
pub fn check_model_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
    let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || "._-:/".contains(c));
    if first_ok && rest_ok && name.len() <= 200 && !name.contains("..") {
        Ok(())
    } else {
        Err("Invalid model name".to_owned())
    }
}

pub(super) fn attachment_name(a: &JsonValue) -> String {
    a.as_object()
        .and_then(|o| o.get("name"))
        .and_then(JsonValue::as_str)
        .unwrap_or("file")
        .to_owned()
}

/// The text a title is made from: the message, or the attached files' names.
pub(super) fn title_source(content: &str, attachments: &[JsonValue]) -> String {
    if content.is_empty() {
        attachments
            .iter()
            .map(attachment_name)
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        content.to_owned()
    }
}

/// `n.toLocaleString('en-GB')` for whole numbers: `8,192`.
pub(crate) fn en_gb(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub(super) fn message_json(m: &Message) -> Value {
    serde_json::to_value(m.fields()).unwrap_or(Value::Null)
}
