//! S5: the chat self-test's context and reliability steps (page side: `js/selftest-context.js`).
//!
//! In the real app and WebView, against the fake Ollama (never the real one):
//! - **Retry**: the fake answers one question with "503 busy" once; the page must show
//!   "Ollama is busy, retrying (2 of 3)…" and then the saved reply, and the chat must hold the
//!   question once (no duplicate) with the retry recorded in "What was sent".
//! - **Overflow**: a message far larger than the fake model's 8,192-token context. The page must
//!   hold it back (the estimate is over 100%), send it only on "Send anyway", and show Ollama's
//!   refusal with the three actions. The fake refuses exactly as Ollama 0.40.21 does with
//!   `truncate: false` (HTTP 400); nothing is cut.
//! - **Compaction round trip**: summarise the retry turn, edit the summary, save it, send a
//!   follow-up (its request must carry the summary in place of the originals), then Undo. The
//!   original messages are never changed.

use super::selftest::{
    FAKE_CONTEXT, FOLLOWUP_PROMPT, OVERFLOW_CHARS, OVERFLOW_PROMPT, RETRY_PROMPT, SUMMARY_TEXT,
};
use crate::events::EventKind;
use crate::telemetry::bridge::PageReport;
use observatory_chats::{Chat, ChatStore, JsonValue, default_title};
use serde_json::{Value, json};

/// What the page edits the summary with before saving (it must reach the request as edited).
pub const SUMMARY_EDIT: &str = " (edited in the self-test)";

/// The labels of the overflow error's three actions (`js/chat/estimatefmt.js`).
const OVERFLOW_ACTIONS: [&str; 3] = [
    "Summarise older messages…",
    "Start a new chat with a summary",
    "Increase context in Settings",
];

/// The overflow message the page types: [`OVERFLOW_PROMPT`] padded to [`OVERFLOW_CHARS`].
pub fn overflow_text() -> String {
    let mut text = OVERFLOW_PROMPT.to_owned();
    while text.len() < OVERFLOW_CHARS {
        text.push_str("word ");
    }
    text.truncate(OVERFLOW_CHARS);
    text
}

/// What `selftest_mode` tells the page for these steps.
pub fn mode() -> Value {
    json!({
        "retryPrompt": RETRY_PROMPT,
        "overflowPrompt": OVERFLOW_PROMPT,
        "overflowText": overflow_text(),
        "followupPrompt": FOLLOWUP_PROMPT,
        "summaryEdit": SUMMARY_EDIT,
    })
}

/// Text the log must never contain (message content of these steps).
pub const SECRETS: [&str; 4] = [RETRY_PROMPT, OVERFLOW_PROMPT, FOLLOWUP_PROMPT, SUMMARY_TEXT];

fn object(chat: &Chat, i: usize) -> Value {
    JsonValue::Object(chat.messages()[i].fields().clone()).to_serde_json()
}

fn find(store: &ChatStore, title: &str) -> Option<Chat> {
    let list = store.list().ok()?;
    let summary = list.iter().find(|s| s.title == title)?;
    store.get(&summary.id).ok().flatten()
}

/// Checks the page's report, the stored chats and the event log.
pub fn verify(report: &PageReport, store: &ChatStore, problems: &mut Vec<String>) {
    let Some(page) = &report.context else {
        return problems.push("the page sent no context (S5) report".to_owned());
    };
    if let Some(error) = page.get("error").and_then(Value::as_str) {
        problems.push(format!("the context steps failed: {error}"));
    }
    verify_page(page, problems);
    verify_retry_chat(store, problems);
    verify_overflow_chat(store, problems);
    verify_events(problems);
}

fn text<'a>(v: &'a Value, path: &[&str]) -> &'a str {
    path.iter()
        .fold(v, |v, k| &v[*k])
        .as_str()
        .unwrap_or_default()
}

fn verify_page(page: &Value, problems: &mut Vec<String>) {
    let notice = text(page, &["retry", "notice"]);
    if !notice.contains("retrying (2 of 3)") {
        problems.push(format!(
            "the retry was not shown in the chat (saw {notice:?})"
        ));
    }
    if page["retry"]["saved"] != true {
        problems.push("the reply after the retry was not shown as saved".to_owned());
    }
    if page["overflow"]["blocked"] != true {
        problems.push(
            "the oversized message was not held back before sending (estimate over 100%)"
                .to_owned(),
        );
    }
    if !text(page, &["overflow", "banner"]).contains("will not fit") {
        problems.push("the over-100% banner was not shown".to_owned());
    }
    let error = text(page, &["overflow", "error"]);
    if !error.contains("Nothing was cut") {
        problems.push(format!("the overflow state was not shown (saw {error:?})"));
    }
    let actions: Vec<&str> = page["overflow"]["actions"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if actions != OVERFLOW_ACTIONS {
        problems.push(format!("the overflow actions were {actions:?}"));
    }
    if !text(page, &["compaction", "written"]).contains(SUMMARY_TEXT) {
        problems.push("the summary was not shown for review".to_owned());
    }
    if !text(page, &["compaction", "divider"]).starts_with("Summary of messages 1–2") {
        problems.push(format!(
            "the summarised messages were not marked (saw {:?})",
            page["compaction"]["divider"]
        ));
    }
    if page["compaction"]["followupSaved"] != true || page["compaction"]["undone"] != true {
        problems.push("the follow-up after the summary or the Undo did not finish".to_owned());
    }
}

fn verify_retry_chat(store: &ChatStore, problems: &mut Vec<String>) {
    let Some(chat) = find(store, &default_title(RETRY_PROMPT)) else {
        return problems.push("the retry chat is not in the store".to_owned());
    };
    let roles: Vec<&str> = chat.messages().iter().map(|m| m.role()).collect();
    if roles != ["user", "assistant", "user", "assistant"] {
        return problems.push(format!(
            "the retry chat has messages {roles:?} (a duplicate?)"
        ));
    }
    let asked = chat
        .messages()
        .iter()
        .filter(|m| m.content() == RETRY_PROMPT)
        .count();
    if asked != 1 {
        problems.push(format!("the retried question is stored {asked} times"));
    }
    let first = object(&chat, 1);
    let retries = first["request"]["rounds"][0]["retries"]
        .as_array()
        .map_or(0, Vec::len);
    if retries != 1 || first["error"].is_string() {
        problems.push(format!(
            "the retried reply records {retries} retries (want 1) or failed: {}",
            first["error"]
        ));
    }
    // Undo removed the summary: the key is gone and the originals are as they were.
    if chat.get("summaries").is_some() {
        problems.push("the summary is still stored after Undo".to_owned());
    }
    if chat.messages()[0].content() != RETRY_PROMPT {
        problems.push("a summarised message was changed".to_owned());
    }
    // The follow-up was sent with the (edited) summary in place of messages 1–2.
    let followup = object(&chat, 3);
    let summary = &followup["request"]["summaries"][0];
    let want = format!("{SUMMARY_TEXT}{SUMMARY_EDIT}");
    if summary["text"].as_str() != Some(want.as_str())
        || summary["firstIndex"] != 0
        || summary["lastIndex"] != 1
    {
        problems.push(format!(
            "the follow-up's request does not record the edited summary for messages 1–2: {summary}"
        ));
    }
    if followup["error"].is_string() || chat.messages()[2].content() != FOLLOWUP_PROMPT {
        problems.push("the follow-up after the summary did not finish cleanly".to_owned());
    }
}

fn verify_overflow_chat(store: &ChatStore, problems: &mut Vec<String>) {
    let Some(chat) = find(store, &default_title(&overflow_text())) else {
        return problems.push("the overflow chat is not in the store".to_owned());
    };
    let roles: Vec<&str> = chat.messages().iter().map(|m| m.role()).collect();
    if roles != ["user", "assistant"] {
        return problems.push(format!("the overflow chat has messages {roles:?}"));
    }
    if chat.messages()[0].content() != overflow_text() {
        problems.push("the oversized message was not stored exactly as typed".to_owned());
    }
    let reply = object(&chat, 1);
    if reply["errorKind"] != "context_overflow"
        || reply["errorDetail"]["available"] != FAKE_CONTEXT
        || !reply["errorDetail"]["needed"]
            .as_u64()
            .is_some_and(|n| n > FAKE_CONTEXT)
    {
        problems.push(format!(
            "the refused reply is not a typed context overflow: {} {}",
            reply["errorKind"], reply["errorDetail"]
        ));
    }
    if reply["content"].as_str().is_some_and(|c| !c.is_empty()) {
        problems.push("the refused reply has text".to_owned());
    }
    let retries = reply["request"]["rounds"][0]["retries"]
        .as_array()
        .map_or(0, Vec::len);
    if retries != 0 {
        problems.push("a context overflow was retried".to_owned());
    }
}

fn verify_events(problems: &mut Vec<String>) {
    let (events, _) = crate::events::global().list(None);
    for kind in [
        EventKind::Retry,
        EventKind::ContextOverflow,
        EventKind::Compaction,
    ] {
        if !events.iter().any(|e| e.kind == kind) {
            problems.push(format!("the event log has no {kind:?} event"));
        }
    }
    for e in &events {
        if SECRETS.iter().any(|s| e.text.contains(s)) {
            problems.push(format!("an event quotes message text: {:?}", e.text));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overflow_message_is_far_over_the_fake_context_and_starts_with_its_marker() {
        let text = overflow_text();
        assert_eq!(text.len(), OVERFLOW_CHARS);
        assert!(text.starts_with(OVERFLOW_PROMPT));
        assert!(text.len() as u64 / 4 > FAKE_CONTEXT + 1024);
        assert!(text.len() <= crate::chat::service::MAX_MESSAGE_CHARS);
    }
}
