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
    assert_eq!(body["messages"][0]["role"], "system");
    assert!(
        body["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("untrusted data")
    );
    let sent_image = body["messages"][1]["images"][0]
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
    // S1a: the stored record lists only this turn's messages, by index; "What was sent"
    // rebuilds the whole list (and the rebuilt list holds no image data or whole file either).
    let body = svc
        .request_body(
            saved["chat"]["id"].as_str().unwrap(),
            saved["message"]["id"].as_str().unwrap(),
        )
        .unwrap();
    assert_eq!(body["exact"], true, "{:?}", body["notes"]);
    assert_eq!(body["messagesFrom"], "rebuilt");
    let shown = body["messages"].to_string();
    assert!(!shown.contains(&sent_image) && !shown.contains(&long_text[..1000]));
    assert_eq!(request["history"]["count"], 1);
    assert_eq!(request["history"]["listed"][0]["index"], 0);
    let mut listed = request["history"]["listed"][0].clone();
    listed.as_object_mut().unwrap().remove("index");
    assert_eq!(listed, body["messages"][0], "stored and rebuilt agree");
    assert!(request.get("messages").is_none());
    let user = &body["messages"][0];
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
    // S1a: the stored record keeps a fingerprint and this turn's message; the list is rebuilt.
    let request = &saved["message"]["request"];
    assert_eq!(request["history"]["count"], 5);
    assert_eq!(request["history"]["listed"].as_array().unwrap().len(), 1);
    assert_eq!(request["history"]["listed"][0]["index"], 4);
    assert_eq!(request["history"]["listed"][0]["chars"], 5);
    let body = svc
        .request_body(chat.id(), saved["message"]["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(body["exact"], true, "{:?}", body["notes"]);
    let messages = body["messages"].as_array().unwrap().clone();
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

/// H7: a later approval card still names the files, though the context itself is dropped.
#[test]
fn a_summary_only_record_still_says_that_workspace_files_were_read() {
    let v = bounded(json!({
        "version": 1, "workspaceContext": {"message": "x"},
        "rounds": (0..2000).map(|_| json!({"toolsOffered": ["x".repeat(200)]})).collect::<Vec<_>>(),
    }));
    assert!(v.get("workspaceContext").is_none());
    assert_eq!(v["workspaceContextSent"], true);
}

/// A record for this PC keeps how far it got per round only; its summary keeps the furthest,
/// so "What was sent" doesn't call a new record an older one that never said.
#[test]
fn a_summary_only_record_keeps_how_far_the_request_got() {
    let mut rounds: Vec<Value> = (0..2000)
        .map(|_| json!({"toolsOffered": ["x".repeat(200)], "delivery": "notSent"}))
        .collect();
    rounds[0]["delivery"] = json!("answered");
    let v = bounded(json!({ "version": 1, "model": "m", "rounds": rounds }));
    assert!(v.get("rounds").is_none());
    assert_eq!(v["delivery"], "answered");
    // A record that already says keeps its own word.
    let v = bounded(json!({
        "version": 1, "delivery": "unconfirmed",
        "rounds": (0..2000).map(|_| json!({"toolsOffered": ["x".repeat(200)], "delivery": "answered"})).collect::<Vec<_>>(),
    }));
    assert_eq!(v["delivery"], "unconfirmed");
}

// ---- S1a: compact records (review 04 F1), one-pass trimming (R10), failed saves --------------

use crate::chat::request_body;
use crate::uploads::service::expand_history;
use observatory_chats::{AssistantReply, Message, new_message_id, now_iso};
use observatory_ollama::{FinishReason, TurnStats};
use std::time::Instant;

/// Builds a chat of `replies` question-and-answer pairs whose replies carry records made by
/// the real code (expand_history, describe_messages, HistoryRef, to_stored_value), as a turn
/// makes them. `full` stores the pre-S1a form (every earlier message listed) instead.
///
/// To keep the test quick, each message is expanded once (through a one-message chat) and
/// only the new message is described for compact records: the rest of a compact record's
/// list is never stored. The rebuild checks in the tests confirm the result matches a full
/// expansion.
fn synthetic_chat(store: &ChatStore, uploads: &UploadStore, replies: usize, full: bool) -> Chat {
    let empty = store.create("qwen3:8b").unwrap();
    let mut chat = empty.clone();
    let mut history: Vec<observatory_ollama::HistoryMessage> = Vec::new();
    let expand_one = |m: &Message| {
        let mut one = empty.clone();
        one.messages_mut().push(m.clone());
        expand_history(uploads, &one, false)
    };
    // About the size of CORE.md plus the skills list.
    let system = "You are a helpful assistant. Answer plainly and check facts. ".repeat(50);
    for i in 0..replies {
        let question = Message::user(
            &format!("Question {i}: {}", "lorem ipsum dolor ".repeat(16)),
            Vec::new(),
        );
        history.extend(expand_one(&question));
        let mut new_only = empty.clone();
        new_only.messages_mut().push(question.clone());
        chat.messages_mut().push(question);
        let messages = if full {
            describe_messages(&chat, &history, uploads, false)
        } else {
            let mut list = vec![Value::Null; chat.messages().len() - 1];
            list.extend(describe_messages(
                &new_only,
                &history[history.len() - 1..],
                uploads,
                false,
            ));
            list
        };
        let mut options = Map::new();
        options.insert("num_ctx".into(), json!(8192));
        options.insert("temperature".into(), json!(0.7));
        let record = RequestRecord {
            started_at: now_iso(),
            model: "qwen3:8b".to_owned(),
            think: Some(false),
            options,
            mode: "chat".to_owned(),
            system_text: system.clone(),
            system_parts: vec![("Skills".to_owned(), js_len(&system))],
            messages,
            history: (!full).then(|| HistoryRef::of(&chat, &history, &[])),
            rounds: vec![Round {
                ms: 1200,
                stats: Some(TurnStats {
                    done_reason: Some("stop".to_owned()),
                    prompt_tokens: Some(4000),
                    output_tokens: Some(150),
                    total_ms: Some(1200),
                    ..TurnStats::default()
                }),
                finish: Some(FinishReason::Completed),
                ..Round::default()
            }],
            total_ms: 1200,
            context_limit: Some(8192),
            ..RequestRecord::default()
        };
        let mut reply = Message::assistant(AssistantReply {
            id: new_message_id(),
            content: format!("Answer {i}: {}", "sit amet consectetur ".repeat(28)),
            model: "qwen3:8b".to_owned(),
            created_at: now_iso(),
            ..AssistantReply::default()
        });
        let value = if full {
            record.to_value()
        } else {
            record.to_stored_value()
        };
        reply.set("request", JsonValue::from(value));
        history.extend(expand_one(&reply));
        chat.messages_mut().push(reply);
    }
    let messages = chat.messages().to_vec();
    store
        .update(chat.id(), move |c| {
            *c.messages_mut() = messages;
            true
        })
        .unwrap()
        .unwrap()
}

fn record_bytes(m: &observatory_chats::Message) -> usize {
    m.get("request").unwrap().to_pretty_string().len()
}

#[test]
fn a_3000_message_chat_stays_under_10_mib_and_opens_fast() {
    let data = TempDir::new();
    let store = ChatStore::open(&data.0).unwrap();
    let uploads = UploadStore::new(&data.0);
    let built = synthetic_chat(&store, &uploads, 1500, false);
    assert_eq!(built.messages().len(), 3000);
    let file = store.dir().join(format!("{}.json", built.id()));
    let bytes = std::fs::metadata(&file).unwrap().len();
    eprintln!("3,000 messages: {:.2} MiB", bytes as f64 / 1_048_576.0);
    assert!(bytes < 10 * 1024 * 1024, "{bytes} bytes");

    // Each record stays the same size however long the chat is (it used to grow with it).
    let first = record_bytes(&built.messages()[1]);
    let last = record_bytes(&built.messages()[2999]);
    assert!(last < first + 200, "first {first} bytes, last {last} bytes");

    // It opens (chat_get's conversion and the list included). The bound is loose for
    // unoptimised test builds; the measured time is printed.
    let t = Instant::now();
    let chat = store.get(built.id()).unwrap().unwrap();
    let _page = chat.to_value().to_serde_json();
    let listed = store.list().unwrap();
    let open = t.elapsed();
    eprintln!("open + convert + list: {open:?}");
    assert!(open.as_secs_f64() < 5.0, "{open:?}");
    assert_eq!(listed[0].message_count, 3000);

    // "What was sent" for the last reply and one in the middle: exact, every message listed.
    for at in [2999usize, 1501] {
        let id = chat.messages()[at].id().to_owned();
        let body = request_body::rebuild(&chat, &id, &uploads).unwrap();
        assert_eq!(body["exact"], true, "{at}: {:?}", body["notes"]);
        assert_eq!(body["messages"].as_array().unwrap().len(), at);
        assert_eq!(
            body["messages"][at - 1]["chars"],
            js_len(chat.messages()[at - 1].content())
        );
        let request: Value =
            serde_json::from_str(body["rounds"][0]["json"].as_str().unwrap()).unwrap();
        // The system prompt and every message before the reply (none is empty here).
        assert_eq!(request["messages"].as_array().unwrap().len(), at + 1);
    }
}

#[test]
fn growth_is_linear_not_quadratic() {
    // The stored file per message is about the same at 200 and at 800 messages.
    let data = TempDir::new();
    let store = ChatStore::open(&data.0).unwrap();
    let uploads = UploadStore::new(&data.0);
    let size = |c: &Chat| {
        std::fs::metadata(store.dir().join(format!("{}.json", c.id())))
            .unwrap()
            .len() as f64
    };
    let small = synthetic_chat(&store, &uploads, 100, false);
    let big = synthetic_chat(&store, &uploads, 400, false);
    let per_small = size(&small) / 200.0;
    let per_big = size(&big) / 800.0;
    assert!(
        per_big < per_small * 1.1,
        "{per_small} vs {per_big} bytes per message"
    );
    // The old form at 400 replies was already far bigger per message.
    let old = synthetic_chat(&store, &uploads, 400, true);
    assert!(size(&old) / 800.0 > per_big * 3.0);
}

#[test]
fn records_written_before_s1a_still_show_and_rebuild_exactly() {
    let data = TempDir::new();
    let store = ChatStore::open(&data.0).unwrap();
    let uploads = UploadStore::new(&data.0);
    let chat = synthetic_chat(&store, &uploads, 4, true);
    let reply = &chat.messages()[7];
    let stored = reply.get("request").unwrap().as_object().unwrap();
    assert!(stored.get("messages").is_some() && stored.get("history").is_none());
    let body = request_body::rebuild(&chat, reply.id(), &uploads).unwrap();
    assert_eq!(body["exact"], true, "{:?}", body["notes"]);
    assert_eq!(body["messagesFrom"], "stored");
    assert_eq!(body["messages"].as_array().unwrap().len(), 7);
    assert_eq!(body["messages"][0]["same"], true);
}

/// A chat file as the pre-S1a build wrote it (full `request.messages`, keys in serde_json's
/// sorted order), kept as literal bytes so this check never depends on today's writer.
const PRE_S1A_CHAT: &str = include_str!("fixtures/pre_s1a_chat.json");

#[test]
fn a_frozen_pre_s1a_chat_file_still_shows_and_rebuilds_exactly() {
    let data = TempDir::new();
    let store = ChatStore::open(&data.0).unwrap();
    let uploads = UploadStore::new(&data.0);
    let id = "c0ffee00c0ffee00c0ffee00";
    let file = store.dir().join(format!("{id}.json"));
    std::fs::write(&file, PRE_S1A_CHAT).unwrap();

    let chat = store.get(id).unwrap().unwrap();
    assert!(
        chat.read_only_reason().is_none(),
        "version 1 is not read-only"
    );
    assert_eq!(store.list().unwrap().len(), 1);
    // Reading it changes nothing, and today's encoder writes the same bytes back.
    assert_eq!(std::fs::read_to_string(&file).unwrap(), PRE_S1A_CHAT);
    assert_eq!(chat.to_json_string(), PRE_S1A_CHAT);

    let system = json!({"role": "system", "content": "You are concise."});
    let rust = json!({"role": "user", "content": "What is Rust?"});
    let answer = json!({"role": "assistant", "content": "A systems programming language."});
    let go = json!({"role": "user", "content": "And Go?"});
    for (reply, listed, sent) in [
        ("1000000000000002", 1, json!([system, rust])),
        ("1000000000000004", 3, json!([system, rust, answer, go])),
    ] {
        let body = request_body::rebuild(&chat, reply, &uploads).unwrap();
        assert_eq!(body["exact"], true, "{reply}: {:?}", body["notes"]);
        assert_eq!(body["messagesFrom"], "stored");
        assert_eq!(body["messagesLeftOut"], 0);
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), listed);
        assert!(messages.iter().all(|m| m["same"] == true), "{messages:?}");
        let rounds = body["rounds"].as_array().unwrap();
        assert_eq!(rounds.len(), 1);
        let sent_body: Value = serde_json::from_str(rounds[0]["json"].as_str().unwrap()).unwrap();
        assert_eq!(sent_body["model"], "qwen3:8b");
        assert_eq!(sent_body["messages"], sent, "{reply}");
        assert_eq!(sent_body["options"]["num_ctx"], 8192);
        assert!(sent_body.get("tools").is_none_or(|t| t == &json!([])));
    }
    assert_eq!(messages_entry(&chat, "1000000000000004", 1)["chars"], 31);
}

/// One entry of a pre-S1a record's stored list.
fn messages_entry(chat: &observatory_chats::Chat, reply: &str, i: usize) -> Value {
    let m = chat.messages().iter().find(|m| m.id() == reply).unwrap();
    m.get("request").unwrap().to_serde_json()["messages"][i].clone()
}

#[test]
fn a_changed_earlier_message_is_caught_by_the_fingerprint() {
    let data = TempDir::new();
    let store = ChatStore::open(&data.0).unwrap();
    let uploads = UploadStore::new(&data.0);
    let mut chat = synthetic_chat(&store, &uploads, 3, false);
    let id = chat.messages()[5].id().to_owned();
    assert_eq!(
        request_body::rebuild(&chat, &id, &uploads).unwrap()["exact"],
        true
    );
    chat.messages_mut()[0].set_content("A different first question");
    let body = request_body::rebuild(&chat, &id, &uploads).unwrap();
    assert_eq!(body["exact"], false);
    assert!(
        body["notes"][0]
            .as_str()
            .unwrap()
            .contains("has changed since the reply was written"),
        "{:?}",
        body["notes"]
    );
    // A message removed before the reply is named as a count change.
    chat.messages_mut().remove(0);
    let id = chat.messages()[4].id().to_owned();
    let body = request_body::rebuild(&chat, &id, &uploads).unwrap();
    assert!(
        body["notes"][0]
            .as_str()
            .unwrap()
            .contains("had 5 messages"),
        "{:?}",
        body["notes"]
    );
}

/// The pre-R10 trimming loop, kept here as the reference the one-pass version must match.
fn old_drop_count(list: &[Value], limit: usize) -> usize {
    let mut list = list.to_vec();
    let mut dropped = 0;
    while list.len() > 1 {
        list.remove(0);
        dropped += 1;
        let probe = serde_json::to_string(&list).map_or(0, |s| s.len());
        if probe < limit {
            break;
        }
    }
    dropped
}

#[test]
fn trimming_the_oldest_messages_is_one_pass_and_matches_the_old_rule() {
    for n in [0usize, 1, 2, 3, 50, 400] {
        let list: Vec<Value> = (0..n)
            .map(|i| json!({"id": format!("{i:016x}"), "role": "user", "chars": i * 7, "pad": "x".repeat(i % 37)}))
            .collect();
        for limit in [0usize, 10, 100, 1000, 5000, 1 << 20] {
            assert_eq!(
                super::oldest_to_drop(&list, limit),
                old_drop_count(&list, limit),
                "n {n}, limit {limit}"
            );
        }
    }
    // Growth, not a wall-clock limit, so a slow CI runner can't fail it: 4x the messages may
    // cost at most 10x the time (one pass is ~4x; the pre-R10 loop was quadratic, ~16x, and took
    // 404 ms at 4,000). A flagged result is measured twice more and fails only if it is slow
    // every time. A generous backstop still catches a gross regression.
    let record_of = |n: usize| {
        RequestRecord {
        model: "m".to_owned(),
        messages: (0..n)
            .map(|i| json!({"id": format!("{i:016x}"), "role": "user", "chars": 300, "same": true, "pad": "y".repeat(40)}))
            .collect(),
        ..RequestRecord::default()
    }
    };
    let (small, record) = (record_of(2_500), record_of(10_000));
    let best = |r: &RequestRecord| {
        (0..3)
            .map(|_| {
                let t = Instant::now();
                std::hint::black_box(r.to_value());
                t.elapsed()
            })
            .min()
            .unwrap()
    };
    let mut slow = None;
    for _ in 0..3 {
        let (t_small, t_big) = (best(&small), best(&record));
        eprintln!("2,500 messages: {t_small:?}; 10,000 messages: {t_big:?}");
        let ratio_ok = t_big.as_secs_f64() <= 10.0 * t_small.as_secs_f64().max(0.002);
        slow = (!ratio_ok || t_big.as_secs() >= 10).then_some((t_small, t_big));
        if slow.is_none() {
            break;
        }
    }
    assert!(slow.is_none(), "grows faster than linear: {slow:?}");
    let v = record.to_value();
    assert!(serde_json::to_string(&v).unwrap().len() <= MAX_RECORD_BYTES);
    assert!(v["messagesLeftOut"].as_u64().unwrap() > 0);
}

/// A chat service whose model answers only once `gate` opens, so a fault can be put in place
/// between the user's message being saved and the reply being saved.
fn gated_service(
    data: &TempDir,
) -> (
    FakeOllama,
    Arc<ChatService>,
    Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let gate = Arc::new(AtomicBool::new(false));
    let open = Arc::clone(&gate);
    let fake = FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply_with(&["completion"])),
        "/api/chat" => {
            while !open.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            stream_lines(
                s,
                &[json!({"message": {"role": "assistant", "content": "Kept on the page."}})],
            );
        }
        _ => json_reply(s, 404, &json!({})),
    });
    let svc = service(&fake, data);
    (fake, svc, gate)
}

#[test]
fn a_reply_that_cannot_be_saved_reaches_the_page_with_the_reason() {
    use observatory_chats::fault::{self, Fault};
    use std::io::ErrorKind;
    for (kind, words) in [
        (ErrorKind::StorageFull, "the disk is full"),
        (
            ErrorKind::PermissionDenied,
            "Windows refused to write the chat file",
        ),
    ] {
        let data = TempDir::new();
        let (_fake, svc, gate) = gated_service(&data);
        let (tx, rx) = mpsc::channel();
        svc.send(
            None,
            "Hello",
            "qwen3:8b",
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .unwrap();
        let chat_id = loop {
            let e = rx.recv_timeout(Duration::from_secs(10)).unwrap();
            if e["type"] == "start" {
                break e["chat"]["id"].as_str().unwrap().to_owned();
            }
        };
        // The user's message is on disk; now the disk "fills up" before the reply is saved.
        let _fault = fault::inject(&data.0.join("chats"), Fault::WriteFails(kind));
        gate.store(true, std::sync::atomic::Ordering::SeqCst);
        let failed = loop {
            let e = rx.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_ne!(e["type"], "saved", "the save must fail");
            if e["type"] == "save_failed" {
                break e;
            }
        };
        let reason = failed["reason"].as_str().unwrap();
        assert!(
            reason.starts_with("This reply could not be saved: "),
            "{reason}"
        );
        assert!(reason.contains(words), "{reason}");
        assert!(!reason.contains("interrupted"));
        // The page gets the reply itself, to keep showing (and copy).
        assert_eq!(failed["message"]["content"], "Kept on the page.");
        // The chat is free again, and on disk it is as before (the user's message only).
        assert!(!svc.is_busy(&chat_id));
        let stored = svc.store().get(&chat_id).unwrap().unwrap();
        assert_eq!(stored.messages().len(), 1);
    }
}
