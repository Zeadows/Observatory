//! S6a: the chat self-test's history steps (page side: `js/selftest-history.js`).
//!
//! In the real app and WebView, against the fake Ollama (never the real one), with synthetic
//! chats written into the temporary data folder before the app starts ([`seed`]):
//! - **Virtualised list**: [`EXTRA_CHATS`] more chats, so only part of the list is drawn. The
//!   page checks the rows' list roles and positions, one tab stop, and End / Up / Home.
//! - **Windowed messages**: a chat of [`LONG_TURNS`] turns. It opens at its end with most
//!   messages as placeholders; "Find in this chat" counts a word that only the first message
//!   has, and going to it draws that message.
//! - **Versions**: in that chat, "Try again" keeps the old reply ("2 / 2"), "‹" shows it again
//!   ("1 / 2"), and editing an earlier question keeps the old one and what followed. The chat
//!   file must then hold the shown conversation in `messages` and the rest in `branches`.
//! - **Branches** (S15): the panel's tree lists those branches; choosing a reply of the old
//!   question's branch shows it, and choosing the edited question goes back to it.

use super::selftest::MODEL;
use crate::telemetry::bridge::PageReport;
use observatory_chats::{AssistantReply, BRANCHES, ChatStore, Message, new_message_id, now_iso};
use serde_json::{Value, json};
use std::path::Path;

/// The long chat's title (the page finds it with the list's search).
pub const LONG_TITLE: &str = "Self-test long chat";
/// Turns (a question and a reply each) in the long chat: well over the windowing threshold.
pub const LONG_TURNS: usize = 80;
/// More chats, so the list is longer than its view.
pub const EXTRA_CHATS: usize = 120;
/// Only the long chat's first question has this word (find must count it once and draw it).
pub const FIRST_MARKER: &str = "SELFTESTMARKERALPHA";
/// What the page edits an earlier question to.
pub const EDIT_TEXT: &str = "Self-test: an edited earlier question";

/// Text the log must never contain (message content of these steps).
pub const SECRETS: [&str; 2] = [FIRST_MARKER, EDIT_TEXT];

/// What `selftest_mode` tells the page for these steps.
pub fn mode() -> Value {
    json!({
        "longTitle": LONG_TITLE,
        "longMessages": LONG_TURNS * 2,
        "extraChats": EXTRA_CHATS,
        "chats": chats(),
        "firstMarker": FIRST_MARKER,
        "editText": EDIT_TEXT,
    })
}

fn reply(text: String) -> Message {
    Message::assistant(AssistantReply {
        id: new_message_id(),
        content: text,
        model: MODEL.to_owned(),
        created_at: now_iso(),
        ..AssistantReply::default()
    })
}

/// Writes the synthetic chats into `data_dir` (before the app opens it).
pub fn seed(data_dir: &Path) -> Result<(), String> {
    let store = ChatStore::open(data_dir).map_err(|e| format!("could not open the store: {e}"))?;
    for i in 0..EXTRA_CHATS {
        let chat = store.create(MODEL).map_err(|e| e.to_string())?;
        store
            .update(chat.id(), |c| {
                c.set_title(&format!("Self-test filler chat {i:03}"));
                c.messages_mut()
                    .push(Message::user(&format!("Filler question {i}"), Vec::new()));
                true
            })
            .map_err(|e| e.to_string())?;
    }
    let long = store.create(MODEL).map_err(|e| e.to_string())?;
    store
        .update(long.id(), |c| {
            c.set_title(LONG_TITLE);
            for t in 0..LONG_TURNS {
                let question = if t == 0 {
                    format!("Turn 1 asks about {FIRST_MARKER}.")
                } else {
                    format!("Turn {} question about lighthouses.", t + 1)
                };
                c.messages_mut().push(Message::user(&question, Vec::new()));
                let mut text = format!("Turn {} answer.\n\n", t + 1);
                for p in 0..(1 + t % 4) {
                    text.push_str(&format!(
                        "Paragraph {p}: lighthouses guide ships along the coast at night.\n\n"
                    ));
                }
                c.messages_mut().push(reply(text));
            }
            true
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// How many chats the store holds at the end: the main, retry and overflow chats, plus these.
pub const fn chats() -> usize {
    3 + EXTRA_CHATS + 1
}

/// Checks the page's report and the long chat as stored.
pub fn verify(report: &PageReport, store: &ChatStore, problems: &mut Vec<String>) {
    let Some(page) = &report.history else {
        return problems.push("the page sent no history (S6a) report".to_owned());
    };
    if let Some(error) = page.get("error").and_then(Value::as_str) {
        problems.push(format!("the history steps failed: {error}"));
    }
    verify_page(page, problems);
    verify_branches(page, problems);
    verify_long_chat(store, problems);
}

fn verify_page(page: &Value, problems: &mut Vec<String>) {
    let list = &page["list"];
    let total = list["total"].as_u64().unwrap_or(0) as usize;
    if total != chats() {
        problems.push(format!(
            "the chat list counts {total} chats, not {}",
            chats()
        ));
    }
    let drawn = list["drawn"].as_u64().unwrap_or(0) as usize;
    if drawn == 0 || drawn >= total {
        problems.push(format!(
            "the chat list drew {drawn} of {total} rows (it must draw only some)"
        ));
    }
    for (key, what) in [
        ("aria", "the list rows lack their list roles or positions"),
        (
            "oneTabStop",
            "the chat list does not have exactly one tab stop",
        ),
        ("endReached", "End did not move to the last chat"),
        ("arrowMoved", "Up did not move to the chat before"),
        ("homeTop", "Home did not move back to the first chat"),
    ] {
        if list[key] != true {
            problems.push(what.to_owned());
        }
    }
    let long = &page["long"];
    let rows = long["rows"].as_u64().unwrap_or(0) as usize;
    if rows != LONG_TURNS * 2 {
        problems.push(format!(
            "the long chat shows {rows} message rows, not {}",
            LONG_TURNS * 2
        ));
    }
    let stubs = long["stubs"].as_u64().unwrap_or(0) as usize;
    if stubs == 0 || stubs >= rows {
        problems.push(format!(
            "the long chat was not windowed ({stubs} of {rows} messages not drawn)"
        ));
    }
    for (key, what) in [
        ("atEnd", "the long chat did not open at its end"),
        ("lastDrawn", "the long chat's last message was not drawn"),
        (
            "findCounted",
            "find did not count the word in a message not drawn",
        ),
        ("findDrew", "going to the match did not draw its message"),
    ] {
        if long[key] != true {
            problems.push(what.to_owned());
        }
    }
    let versions = &page["versions"];
    for (key, label) in [
        ("regenerated", "2 / 2"),
        ("switchedBack", "1 / 2"),
        ("edited", "2 / 2"),
    ] {
        let seen = versions[key].as_str().unwrap_or_default();
        if seen != label {
            problems.push(format!(
                "versions: after {key} the control read {seen:?}, not {label:?}"
            ));
        }
    }
}

/// S15: the branch tree. Its rows: the 78 turns before the edit, the old question up to the last
/// one, that one's two replies, and the edited question.
fn verify_branches(page: &Value, problems: &mut Vec<String>) {
    let branches = &page["branches"];
    for (key, expected) in [
        ("rows", json!(5)),
        ("oneTabStop", json!(true)),
        ("shown", json!(LONG_TURNS * 2)),
        ("back", json!("2 / 2")),
        ("closed", json!(true)),
    ] {
        if branches[key] != expected {
            problems.push(format!(
                "branches: {key} was {}, not {expected}",
                branches[key]
            ));
        }
    }
}

fn verify_long_chat(store: &ChatStore, problems: &mut Vec<String>) {
    let Some(summary) = store
        .list()
        .unwrap_or_default()
        .into_iter()
        .find(|s| s.title == LONG_TITLE)
    else {
        return problems.push("the long chat is not in the store".to_owned());
    };
    let Ok(Some(chat)) = store.get(&summary.id) else {
        return problems.push("the long chat could not be read back".to_owned());
    };
    // Try again, switch back, then edit question 79: shown are 78 turns, the edited question
    // and its reply; kept are the regenerated reply and the old turns 79 and 80.
    let shown = chat.messages();
    if shown.len() != LONG_TURNS * 2 - 2 {
        problems.push(format!(
            "the long chat shows {} messages, not {}",
            shown.len(),
            LONG_TURNS * 2 - 2
        ));
    }
    if shown.iter().rev().nth(1).map(Message::content) != Some(EDIT_TEXT) {
        problems.push("the edited question is not in the conversation shown".to_owned());
    }
    let kept = chat.branch_messages();
    if kept.len() != 5 || chat.get(BRANCHES).is_none() {
        problems.push(format!(
            "the long chat keeps {} other messages, not 5",
            kept.len()
        ));
    }
    if !kept
        .iter()
        .any(|m| m.content() == format!("Turn {LONG_TURNS} question about lighthouses."))
    {
        problems.push("the old question and what followed were not kept".to_owned());
    }
    match observatory_chats::local_v1::decode_chat(chat.to_json_string().as_bytes()) {
        Ok(back) if back.messages() == shown => {}
        _ => problems.push("the long chat does not read back as LOCAL v1".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn the_seed_makes_a_long_chat_with_one_marker_and_many_chats() {
        let dir = TempDir::new();
        seed(&dir.0).unwrap();
        let store = ChatStore::open(&dir.0).unwrap();
        let list = store.list().unwrap();
        assert_eq!(list.len(), EXTRA_CHATS + 1);
        let long = list.iter().find(|s| s.title == LONG_TITLE).unwrap();
        let chat = store.get(&long.id).unwrap().unwrap();
        assert_eq!(chat.messages().len(), LONG_TURNS * 2);
        let marked = chat
            .messages()
            .iter()
            .filter(|m| m.content().contains(FIRST_MARKER))
            .count();
        assert_eq!(marked, 1);
        assert!(chat.messages()[0].content().contains(FIRST_MARKER));
        assert_eq!(chat.model(), MODEL);
    }
}
