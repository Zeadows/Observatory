//! Input checks and small text helpers, LOCAL's validation rules (also used by the other
//! services).

use super::MAX_MESSAGE_CHARS;
use observatory_chats::{ChatError, JsonValue, Message, default_title, is_valid_chat_id};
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

/// The line a "new chat with a summary" starts with (`compactfmt.js` `newChatDraft`).
const SUMMARY_LEAD: &str = "Here is a summary of an earlier chat, for context:";
const CONTINUED: &str = " (continued)";

/// The owner's own words ahead of a summary in `content`, or `None` when it holds none.
fn before_summary(content: &str) -> Option<&str> {
    content.find(SUMMARY_LEAD).map(|at| content[..at].trim())
}

/// True when a first message is a summary with nothing of the owner's ahead of it.
pub(super) fn is_summary_only(content: &str) -> bool {
    before_summary(content).is_some_and(str::is_empty)
}

/// The title of a chat from its first message. A summary is context, not the owner's words, so
/// it never becomes a title: such a chat is named after the one it continues.
pub(super) fn first_message_title(
    content: &str,
    attachments: &[JsonValue],
    original: Option<&str>,
) -> String {
    match before_summary(content) {
        None => default_title(&title_source(content, attachments)),
        Some("") => continued_title(original),
        Some(own) => default_title(own),
    }
}

/// "<the earlier chat's title> (continued)", or "Continued chat" when it has no title of its own.
fn continued_title(original: Option<&str>) -> String {
    // A chat titled from its summary before this was fixed has no title worth carrying on.
    let own = original
        .map(|t| t.strip_suffix(CONTINUED).unwrap_or(t).trim())
        .filter(|t| !t.is_empty() && *t != "New chat" && !t.starts_with("Here is a summary of"));
    let Some(base) = own else {
        return "Continued chat".to_owned();
    };
    let room = 60 - CONTINUED.len();
    if js_len(base) <= room {
        return format!("{base}{CONTINUED}");
    }
    let units: Vec<u16> = base.encode_utf16().take(room - 3).collect();
    let cut = String::from_utf16_lossy(&units);
    format!("{}...{CONTINUED}", cut.trim_end_matches('\u{fffd}'))
}

/// The text a title is made from: the message, or the attached files' names.
fn title_source(content: &str, attachments: &[JsonValue]) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    const DRAFT: &str = "Here is a summary of an earlier chat, for context:\n\n- **User** asked for a calculator.\n\nNow add history.";

    #[test]
    fn the_page_writes_the_summary_line_the_titles_look_for() {
        assert!(include_str!("../../../../ui/js/chat/compactfmt.js").contains(SUMMARY_LEAD));
    }

    #[test]
    fn a_title_is_never_taken_from_a_summary() {
        assert_eq!(
            first_message_title(DRAFT, &[], Some("simple rust gui calculator")),
            "simple rust gui calculator (continued)"
        );
        assert_eq!(first_message_title(DRAFT, &[], None), "Continued chat");
        assert_eq!(
            first_message_title(DRAFT, &[], Some("New chat")),
            "Continued chat"
        );
        // A chat already titled from a summary passes nothing on.
        assert_eq!(
            first_message_title(
                DRAFT,
                &[],
                Some("Here is a summary of an earlier chat, for...")
            ),
            "Continued chat"
        );
        // Continuing a continuation does not stack the words.
        assert_eq!(
            first_message_title(DRAFT, &[], Some("calculator (continued)")),
            "calculator (continued)"
        );
        let long = first_message_title(DRAFT, &[], Some(&"x".repeat(60)));
        assert_eq!(long, format!("{}... (continued)", "x".repeat(45)));
        assert_eq!(js_len(&long), 60);
        // The owner's own words ahead of the summary still make the title.
        assert_eq!(
            first_message_title(&format!("Add history\n\n{DRAFT}"), &[], Some("calculator")),
            "Add history"
        );
        assert_eq!(
            first_message_title("an ordinary question", &[], Some("calculator")),
            "an ordinary question"
        );
    }
}
