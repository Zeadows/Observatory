//! The "What was sent" record: bounded, and never any file bytes or image data.

use super::*;
use crate::chat::service::ChatService;
use crate::test_support::{FakeOllama, TempDir, json_reply, show_reply_with, stream_lines};
use observatory_chats::{ChatStore, Format, NewUpload, SettingsStore};
use observatory_ollama::{OllamaClient, RetryPolicy, StreamConfig};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

/// A tiny valid PNG (1×1).
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn service(fake: &FakeOllama, data: &TempDir) -> Arc<ChatService> {
    Arc::new(ChatService::new(
        ChatStore::open(&data.0).unwrap(),
        Arc::new(SettingsStore::open(&data.0).unwrap()),
        OllamaClient::new(fake.addr).unwrap(),
        StreamConfig {
            first_byte_timeout: Duration::from_secs(5),
            stall_timeout: Duration::from_secs(10),
            retry: RetryPolicy {
                max_attempts: 1,
                initial_delay: Duration::from_millis(10),
                multiplier: 1.0,
                max_delay: Duration::from_millis(10),
            },
            max_line_bytes: 1024 * 1024,
        },
    ))
}

#[test]
fn a_reply_with_files_records_them_by_id_and_name_never_their_bytes() {
    let fake = FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply_with(&["completion", "vision"])),
        "/api/chat" => stream_lines(
            s,
            &[json!({"message": {"role": "assistant", "content": "Seen."}})],
        ),
        _ => json_reply(s, 404, &json!({})),
    });
    let data = TempDir::new();
    let svc = service(&fake, &data);
    let long_text = format!("START{}", "abcdefghij".repeat(2000));
    let text = svc
        .uploads()
        .save(NewUpload {
            name: "notes.txt".to_owned(),
            bytes: long_text.clone().into_bytes(),
            format: Some(Format::Text),
            text: long_text.clone(),
            ..NewUpload::default()
        })
        .unwrap();
    let image = svc
        .uploads()
        .save(NewUpload {
            name: "dot.png".to_owned(),
            bytes: PNG.to_vec(),
            format: Some(Format::Png),
            width: Some(1),
            height: Some(1),
            ..NewUpload::default()
        })
        .unwrap();
    let (tx, rx) = mpsc::channel();
    svc.send_with_files(
        None,
        "What is in these?",
        "qwen3:8b",
        &[text.id().to_owned(), image.id().to_owned()],
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
    )
    .unwrap();
    let saved = loop {
        let e = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        if e["type"] == "saved" {
            break e;
        }
    };
    // The model did get the image (base64) ...
    let body = &fake.chat_bodies()[0];
    let sent_image = body["messages"][0]["images"][0]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!sent_image.is_empty());
    // ... but the record holds only references.
    let request = &saved["message"]["request"];
    let raw = request.to_string();
    assert!(!raw.contains(&sent_image), "no image data in the record");
    assert!(
        !raw.contains(&long_text[..1000]),
        "no whole file text in the record"
    );
    let user = &request["messages"][0];
    assert_eq!(user["images"], 1);
    let files = user["attachments"].as_array().unwrap();
    assert_eq!(files[0]["id"], text.id());
    assert_eq!(files[0]["name"], "notes.txt");
    assert_eq!(files[0]["chars"], long_text.len());
    assert_eq!(
        files[0]["head"].as_str().unwrap().chars().count(),
        HEAD_CHARS
    );
    assert!(files[0]["head"].as_str().unwrap().starts_with("START"));
    assert_eq!(files[1]["id"], image.id());
    assert_eq!(files[1]["kind"], "image");
    assert_eq!(files[1]["sent"], "the image itself");
    assert!(files[1].get("head").is_none());
    // The rest of the request.
    assert_eq!(request["version"], 1);
    assert_eq!(request["model"], "qwen3:8b");
    assert_eq!(request["mode"], "chat");
    assert_eq!(request["contextLimit"], 8192);
    assert_eq!(request["rounds"].as_array().unwrap().len(), 1);
    assert_eq!(request["rounds"][0]["finish"], "completed");
    assert_eq!(request["rounds"][0]["toolsOffered"], json!([]));
    assert!(request["totalMs"].is_u64());
    assert!(request.get("trimmed").is_none());
}

#[test]
fn skipped_and_changed_messages_say_why() {
    let fake = FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply_with(&["completion"])),
        "/api/chat" => stream_lines(
            s,
            &[json!({"message": {"role": "assistant", "content": "Ok."}})],
        ),
        _ => json_reply(s, 404, &json!({})),
    });
    let data = TempDir::new();
    let svc = service(&fake, &data);
    let chat = svc.store().create("qwen3:8b").unwrap();
    svc.store()
        .update(chat.id(), |c| {
            c.messages_mut()
                .push(observatory_chats::Message::user("first", Vec::new()));
            c.messages_mut().push(observatory_chats::Message::assistant(
                observatory_chats::AssistantReply {
                    id: observatory_chats::new_message_id(),
                    content: String::new(),
                    thinking: "pondering".to_owned(),
                    model: "qwen3:8b".to_owned(),
                    stopped: true,
                    ..observatory_chats::AssistantReply::default()
                },
            ));
            c.messages_mut()
                .push(observatory_chats::Message::user("second", Vec::new()));
            c.messages_mut().push(observatory_chats::Message::assistant(
                observatory_chats::AssistantReply {
                    id: observatory_chats::new_message_id(),
                    content: "An answer".to_owned(),
                    thinking: "reasons".to_owned(),
                    model: "qwen3:8b".to_owned(),
                    ..observatory_chats::AssistantReply::default()
                },
            ));
            true
        })
        .unwrap();
    let (tx, rx) = mpsc::channel();
    svc.send(
        Some(chat.id()),
        "third",
        "qwen3:8b",
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
    )
    .unwrap();
    let saved = loop {
        let e = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        if e["type"] == "saved" {
            break e;
        }
    };
    let messages = saved["message"]["request"]["messages"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(messages.len(), 5);
    assert_eq!(messages[0]["same"], true);
    assert!(
        messages[1]["skipped"]
            .as_str()
            .unwrap()
            .contains("empty reply")
    );
    assert_eq!(messages[3]["note"], "its reasoning is not sent again");
    assert_eq!(messages[4]["chars"], 5);
}

#[test]
fn a_huge_record_is_trimmed_to_the_cap_and_says_so() {
    let record = RequestRecord {
        started_at: "2026-12-09T00:00:00.000Z".to_owned(),
        model: "m".to_owned(),
        mode: "chat".to_owned(),
        system_text: "s".repeat(300_000),
        messages: (0..5000)
            .map(|i| json!({"id": format!("{i:024x}"), "role": "user", "chars": 10, "attachments": [{"id": "a", "name": "n", "head": "h".repeat(200)}]}))
            .collect(),
        rounds: vec![Round {
            tool_calls: vec![call_value("read_file", &json!({"path": "p".repeat(1000)}))],
            results: vec![result_value("read_file", ("lookupId", "x"), "done", &"o".repeat(5000))],
            ..Round::default()
        }],
        ..RequestRecord::default()
    };
    let v = record.to_value();
    let size = serde_json::to_string(&v).unwrap().len();
    assert!(size <= MAX_RECORD_BYTES, "{size}");
    let note = v["trimmed"].as_str().unwrap();
    assert!(note.starts_with("Trimmed to fit"), "{note}");
    assert_eq!(v["system"]["textTrimmed"], true);
    assert_eq!(v["system"]["chars"], 300_000, "the real length is kept");
    assert!(v["messagesLeftOut"].as_u64().unwrap() > 0);
    assert_eq!(v["model"], "m");
}

#[test]
fn big_tool_results_sent_back_are_dropped_before_the_conversation() {
    let record = RequestRecord {
        model: "m".to_owned(),
        system_text: "Be brief.".to_owned(),
        messages: vec![json!({"id": "a", "role": "user", "chars": 2, "same": true})],
        extra: (0..20)
            .map(|_| json!({"role": "tool", "tool_name": "read_file", "content": "x".repeat(20_000)}))
            .collect(),
        ..RequestRecord::default()
    };
    let v = record.to_value();
    assert!(serde_json::to_string(&v).unwrap().len() <= MAX_RECORD_BYTES);
    assert_eq!(v["extra"], Value::Null);
    assert!(
        v["trimmed"]
            .as_str()
            .unwrap()
            .contains("tool results sent back")
    );
    assert_eq!(
        v["system"]["text"], "Be brief.",
        "the system prompt stays whole"
    );
    assert_eq!(v["messages"].as_array().unwrap().len(), 1);
}

#[test]
fn a_small_record_is_kept_whole() {
    let record = RequestRecord {
        model: "m".to_owned(),
        system_text: "Be brief.".to_owned(),
        system_parts: vec![("Your custom instructions".to_owned(), 9)],
        ..RequestRecord::default()
    };
    let v = record.to_value();
    assert!(v.get("trimmed").is_none());
    assert_eq!(v["system"]["text"], "Be brief.");
    assert_eq!(v["system"]["parts"][0]["label"], "Your custom instructions");
}

#[test]
fn nothing_but_a_summary_is_kept_when_even_trimming_is_not_enough() {
    let v = bounded(json!({
        "version": 1,
        "model": "m",
        "rounds": (0..2000).map(|_| json!({"toolsOffered": ["x".repeat(200)]})).collect::<Vec<_>>(),
    }));
    assert_eq!(v["model"], "m");
    assert!(v.get("rounds").is_none());
    assert!(v["trimmed"].as_str().unwrap().contains("only its summary"));
}
