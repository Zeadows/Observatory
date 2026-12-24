//! Stage S5 against the fake Ollama: context overflow (typed, never truncated), visible
//! retries, the truncation backstop, the effective context, the pre-send estimate and the
//! manual summary round trip. Never talks to the real Ollama.

use super::*;
use crate::chat::context::{ContextPolicy, SUMMARY_INSTRUCTIONS};
use crate::events::EventKind;
use crate::test_support::{
    FakeOllama, TempDir, chunk_line, done_line, done_line_for, end_chunks, json_reply,
    overflow_reply, show_reply, show_reply_with, stream_head,
};
use observatory_chats::{AssistantReply, new_message_id, now_iso};
use observatory_ollama::RetryPolicy;
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

fn config(attempts: u32) -> StreamConfig {
    StreamConfig {
        first_byte_timeout: Duration::from_secs(5),
        stall_timeout: Duration::from_secs(10),
        retry: RetryPolicy {
            max_attempts: attempts,
            initial_delay: Duration::from_millis(10),
            multiplier: 2.0,
            max_delay: Duration::from_millis(40),
        },
        max_line_bytes: 1024 * 1024,
    }
}

fn service_with(addr: SocketAddr, dir: &TempDir, attempts: u32) -> Arc<ChatService> {
    Arc::new(ChatService::new(
        ChatStore::open(&dir.0).unwrap(),
        Arc::new(SettingsStore::open(&dir.0).unwrap()),
        OllamaClient::new(addr).unwrap(),
        config(attempts),
    ))
}

fn channel() -> (Sink, Receiver<Value>) {
    let (tx, rx) = mpsc::channel();
    (
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
        rx,
    )
}

fn until_saved(rx: &Receiver<Value>) -> Vec<Value> {
    let mut events = Vec::new();
    loop {
        let e = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("an event within 10 s");
        let last = e["type"] == "saved";
        events.push(e);
        if last {
            return events;
        }
    }
}

fn types(events: &[Value]) -> Vec<&str> {
    events.iter().map(|e| e["type"].as_str().unwrap()).collect()
}

fn streamed(s: &mut TcpStream, body: &Value, text: &str) {
    stream_head(s);
    chunk_line(
        s,
        json!({"message": {"role": "assistant", "content": text}}),
    )
    .unwrap();
    chunk_line(s, done_line_for(body)).unwrap();
    end_chunks(s);
}

/// A fake model with a context of `limit` tokens that refuses bigger requests exactly as Ollama
/// 0.40.21 does with `truncate: false`, and writes summaries when asked with the summary
/// instructions.
fn context_fake(limit: u64) -> FakeOllama {
    FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/chat" => {
            let needed = crate::test_support::prompt_tokens_of(&req.body);
            if req.body["truncate"] == false && needed > limit {
                overflow_reply(s, needed, limit);
            } else if req.body["messages"][0]["content"] == SUMMARY_INSTRUCTIONS
                || req.body["messages"][0]["content"] == crate::chat::context::COMPACT_INSTRUCTIONS
            {
                streamed(s, &req.body, "- They said hello twice.");
            } else {
                streamed(s, &req.body, "Fine.");
            }
        }
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

fn user(content: &str) -> Message {
    Message::user(content, Vec::new())
}

fn reply(content: &str) -> Message {
    Message::assistant(AssistantReply {
        id: new_message_id(),
        content: content.to_owned(),
        model: "qwen3:8b".to_owned(),
        created_at: now_iso(),
        ..AssistantReply::default()
    })
}

fn seeded(svc: &ChatService, messages: Vec<Message>) -> Chat {
    let chat = svc.store().create("qwen3:8b").unwrap();
    svc.store()
        .update(chat.id(), |c| {
            c.messages_mut().extend(messages);
            true
        })
        .unwrap()
        .unwrap()
}

fn kinds(svc: &ChatService) -> Vec<EventKind> {
    svc.events().list(None).0.iter().map(|e| e.kind).collect()
}

#[test]
fn an_over_long_request_is_refused_typed_and_never_truncated() {
    let fake = context_fake(50);
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 3);
    let (sink, rx) = channel();
    svc.send(None, &"word ".repeat(200), "qwen3:8b", sink)
        .unwrap();
    let events = until_saved(&rx);
    assert_eq!(
        types(&events),
        ["start", "turn_started", "error", "turn_finished", "saved"],
        "an overflow is not retried"
    );
    let needed = crate::test_support::prompt_tokens_of(&fake.chat_bodies()[0]);
    assert_eq!(
        events[2]["overflow"],
        json!({"needed": needed, "available": 50})
    );
    let message = &events[4]["message"];
    let error = message["error"].as_str().unwrap();
    assert!(
        error.starts_with("This chat no longer fits the model's memory."),
        "{error}"
    );
    assert!(error.contains("room for 50"));
    assert!(error.contains("Nothing was cut"));
    assert_eq!(message["errorKind"], "context_overflow");
    assert_eq!(message["errorDetail"]["available"], 50);
    // The request asked Ollama never to truncate, and was sent once.
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["truncate"], false);
    assert_eq!(kinds(&svc), [EventKind::ContextOverflow]);
    // The user's message is kept; nothing was dropped from the chat.
    let chat_id = events[0]["chat"]["id"].as_str().unwrap();
    let chat = svc.store().get(chat_id).unwrap().unwrap();
    assert_eq!(chat.messages().len(), 2);
}

#[test]
fn a_busy_ollama_is_retried_visibly_and_the_message_is_not_duplicated() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let fake = FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/chat" if seen.fetch_add(1, Ordering::SeqCst) == 0 => {
            json_reply(s, 503, &json!({"error": "server busy, please try again"}));
        }
        "/api/chat" => streamed(s, &req.body, "After the wait."),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 3);
    let (sink, rx) = channel();
    svc.send(None, "Hello", "qwen3:8b", sink).unwrap();
    let events = until_saved(&rx);
    assert_eq!(
        types(&events),
        [
            "start",
            "turn_started",
            "retry",
            "text_delta",
            "usage",
            "turn_finished",
            "saved"
        ]
    );
    assert_eq!(events[2]["attempt"], 2);
    assert_eq!(events[2]["max_attempts"], 3);
    assert_eq!(events[2]["message"], "Ollama is busy, retrying (2 of 3)…");
    let message = &events[6]["message"];
    assert_eq!(message["content"], "After the wait.");
    let retries = &message["request"]["rounds"][0]["retries"];
    assert_eq!(retries.as_array().unwrap().len(), 1);
    assert_eq!(retries[0]["attempt"], 1);
    assert_eq!(retries[0]["error"], "server busy, please try again");
    // The stored record is camelCase (js/chat/sentfmt.js reads `waitedMs`); the stream event
    // above is snake_case like every ChatEvent.
    assert!(retries[0]["waitedMs"].is_u64(), "{retries}");
    assert!(events[2]["wait_ms"].is_u64() && events[2].get("waitMs").is_none());
    // Both attempts carried the same body; the chat holds one question and one answer.
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[0], bodies[1]);
    let chat_id = events[0]["chat"]["id"].as_str().unwrap();
    let chat = svc.store().get(chat_id).unwrap().unwrap();
    let roles: Vec<&str> = chat.messages().iter().map(Message::role).collect();
    assert_eq!(roles, ["user", "assistant"]);
    // The fake reports a 1 s load, so the log also has the model load.
    assert_eq!(kinds(&svc), [EventKind::Retry, EventKind::ModelLoad]);
}

#[test]
fn retry_after_a_failure_resends_the_same_turn_without_a_second_question() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let fake = FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/chat" if seen.fetch_add(1, Ordering::SeqCst) == 0 => {
            json_reply(s, 500, &json!({"error": "model failed to load"}));
        }
        "/api/chat" => streamed(s, &req.body, "Second time lucky."),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 3);
    let (sink, rx) = channel();
    svc.send(None, "Hello", "qwen3:8b", sink).unwrap();
    let first = until_saved(&rx);
    assert_eq!(
        first.last().unwrap()["message"]["error"],
        "model failed to load"
    );
    assert_eq!(fake.chat_bodies().len(), 1, "a load failure is not retried");
    // The page's Retry button is Regenerate: the failed reply goes, the question stays.
    let chat_id = first[0]["chat"]["id"].as_str().unwrap().to_owned();
    let (sink, rx) = channel();
    svc.regenerate(&chat_id, "qwen3:8b", sink).unwrap();
    let second = until_saved(&rx);
    assert_eq!(
        second.last().unwrap()["message"]["content"],
        "Second time lucky."
    );
    let chat = svc.store().get(&chat_id).unwrap().unwrap();
    let roles: Vec<&str> = chat.messages().iter().map(Message::role).collect();
    assert_eq!(roles, ["user", "assistant"]);
    let bodies = fake.chat_bodies();
    assert_eq!(bodies[0]["messages"], bodies[1]["messages"]);
}

#[test]
fn a_prompt_evaluated_far_below_the_estimate_is_flagged() {
    // An Ollama that ignores `truncate: false` and evaluates only a few tokens.
    let fake = FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/chat" => {
            stream_head(s);
            chunk_line(s, json!({"message": {"content": "Partial memory."}})).unwrap();
            chunk_line(s, done_line()).unwrap(); // prompt_eval_count 12
            end_chunks(s);
        }
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let (sink, rx) = channel();
    svc.send(None, &"long text ".repeat(100), "qwen3:8b", sink)
        .unwrap();
    let message = until_saved(&rx).pop().unwrap()["message"].clone();
    let flag = &message["stats"]["possibleTruncation"];
    assert_eq!(flag["evaluated"], 12);
    assert!(flag["estimated"].as_u64().unwrap() > 200, "{flag}");
    assert_eq!(flag["gapPct"], 30);
    assert_eq!(message["request"]["possibleTruncation"], *flag);
    assert_eq!(
        kinds(&svc),
        [EventKind::ModelLoad, EventKind::PossibleTruncation]
    );
    let (events, _) = svc.events().list(None);
    assert!(
        events[1].text.contains("12 prompt tokens"),
        "{}",
        events[1].text
    );

    // A count close to the estimate is not flagged.
    let fair = context_fake(100_000);
    let dir = TempDir::new();
    let svc = service_with(fair.addr, &dir, 1);
    let (sink, rx) = channel();
    svc.send(None, &"long text ".repeat(100), "qwen3:8b", sink)
        .unwrap();
    let message = until_saved(&rx).pop().unwrap()["message"].clone();
    assert!(
        message["stats"].get("possibleTruncation").is_none(),
        "{message}"
    );
}

#[test]
fn the_truncation_check_can_be_turned_off() {
    let fake = FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/chat" => {
            stream_head(s);
            chunk_line(s, done_line()).unwrap();
            end_chunks(s);
        }
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let dir = TempDir::new();
    let svc = Arc::new(
        ChatService::new(
            ChatStore::open(&dir.0).unwrap(),
            Arc::new(SettingsStore::open(&dir.0).unwrap()),
            OllamaClient::new(fake.addr).unwrap(),
            config(1),
        )
        .with_policy(ContextPolicy {
            truncation_gap_pct: 100,
            ..ContextPolicy::default()
        }),
    );
    let (sink, rx) = channel();
    svc.send(None, &"long text ".repeat(100), "qwen3:8b", sink)
        .unwrap();
    let message = until_saved(&rx).pop().unwrap()["message"].clone();
    assert!(message["stats"].get("possibleTruncation").is_none());
}

#[test]
fn the_effective_context_comes_from_the_loaded_model_never_the_trained_length() {
    let fake = FakeOllama::start(|req, s| match req.path.as_str() {
        // No num_ctx in the model's parameters; trained for 40960.
        "/api/show" => json_reply(
            s,
            200,
            &json!({
                "model_info": {"general.architecture": "llama", "llama.context_length": 131_072},
                "parameters": "stop \"<|eot_id|>\"",
                "capabilities": ["completion"],
            }),
        ),
        "/api/ps" => json_reply(
            s,
            200,
            &json!({"models": [{"name": "llama3.1:8b", "context_length": 4096}]}),
        ),
        "/api/chat" => streamed(s, &req.body, "ok"),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let estimate = svc.estimate(None, "llama3.1:8b", "Hi", &[]).unwrap();
    let e = &estimate["estimate"];
    assert_eq!(e["effective"], 4096);
    assert_eq!(e["source"], "loaded");
    assert_eq!(e["trained"], 131_072);
    let (sink, rx) = channel();
    svc.send(None, "Hi", "llama3.1:8b", sink).unwrap();
    let message = until_saved(&rx).pop().unwrap()["message"].clone();
    assert_eq!(message["stats"]["contextLimit"], 4096);
    assert_eq!(message["request"]["estimate"]["source"], "loaded");
}

#[test]
fn the_estimate_covers_the_whole_request_and_says_when_it_will_not_fit() {
    let fake = context_fake(8192);
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    SettingsStore::open(&dir.0)
        .unwrap()
        .update(|s| s.set("systemPrompt", "Answer in French."))
        .unwrap();
    let chat = seeded(&svc, vec![user("First question"), reply("First answer")]);
    let small = svc
        .estimate(Some(chat.id()), "qwen3:8b", "Next", &[])
        .unwrap();
    let e = &small["estimate"];
    assert_eq!(e["method"], "chars/4");
    assert_eq!(e["level"], "ok");
    assert_eq!(e["effective"], 8192);
    assert_eq!(e["source"], "model");
    assert_eq!(e["reserve"], 1024);
    assert_eq!(e["parts"]["draft"], 4);
    assert!(e["parts"]["system"].as_u64().unwrap() >= "Answer in French.".len() as u64);
    assert!(e["parts"]["history"].as_u64().unwrap() >= 26);
    // 85 % of 8192 with the allowance: a warning; past the context: "over".
    let near = svc
        .estimate(Some(chat.id()), "qwen3:8b", &"x".repeat(4 * 6200), &[])
        .unwrap();
    assert_eq!(near["estimate"]["level"], "warn");
    let over = svc
        .estimate(Some(chat.id()), "qwen3:8b", &"x".repeat(4 * 7400), &[])
        .unwrap();
    assert_eq!(over["estimate"]["level"], "over");
    // Estimating sends nothing to the model and writes nothing.
    assert!(fake.chat_bodies().is_empty());
    assert!(!dir.0.join("skills-audit.jsonl").exists());
    assert_eq!(svc.store().get(chat.id()).unwrap().unwrap(), chat);
}

#[test]
fn the_estimate_calibrates_from_the_last_reply() {
    let fake = context_fake(100_000);
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let (sink, rx) = channel();
    svc.send(None, "Hello there, how are you today?", "qwen3:8b", sink)
        .unwrap();
    let saved = until_saved(&rx);
    let chat_id = saved[0]["chat"]["id"].as_str().unwrap();
    let estimate = svc
        .estimate(Some(chat_id), "qwen3:8b", "And now?", &[])
        .unwrap();
    assert_eq!(estimate["estimate"]["method"], "calibrated");
    assert_eq!(estimate["lastReply"]["outputTokens"], 50);
}

#[test]
fn a_summary_round_trip_never_touches_the_original_messages() {
    let fake = context_fake(100_000);
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let chat = seeded(
        &svc,
        vec![
            user("ALPHA question"),
            reply("ALPHA answer"),
            user("BETA question"),
            reply("BETA answer"),
        ],
    );
    let ids: Vec<String> = chat.messages().iter().map(|m| m.id().to_owned()).collect();
    let original_messages = svc
        .store()
        .get(chat.id())
        .unwrap()
        .unwrap()
        .messages()
        .to_vec();

    // Ranges must be whole turns.
    assert!(
        svc.summarise(chat.id(), &ids[1], &ids[3], "qwen3:8b")
            .is_err()
    );
    // 1. Write a summary for review: nothing is saved yet.
    let draft = svc
        .summarise(chat.id(), &ids[0], &ids[1], "qwen3:8b")
        .unwrap();
    assert_eq!(draft["text"], "- They said hello twice.");
    assert_eq!(draft["count"], 2);
    assert_eq!(draft["instructions"], SUMMARY_INSTRUCTIONS);
    let summary_body = fake.chat_bodies().pop().unwrap();
    assert_eq!(summary_body["messages"][0]["content"], SUMMARY_INSTRUCTIONS);
    let transcript = summary_body["messages"][1]["content"].as_str().unwrap();
    let first: Value = serde_json::from_str(transcript.lines().next().unwrap()).unwrap();
    assert_eq!(first["user_message"], "ALPHA question");
    assert!(!transcript.contains("BETA"));
    assert!(
        svc.store()
            .get(chat.id())
            .unwrap()
            .unwrap()
            .get("summaries")
            .is_none()
    );

    // 2. Save it, edited by the owner.
    let saved = svc
        .summary_save(
            chat.id(),
            &ids[0],
            &ids[1],
            "ALPHA was discussed (edited).",
            "qwen3:8b",
        )
        .unwrap();
    let summary_id = saved["active"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(saved["active"][0]["firstIndex"], 0);
    assert_eq!(saved["active"][0]["lastIndex"], 1);
    let stored = svc.store().get(chat.id()).unwrap().unwrap();
    assert_eq!(
        stored.messages(),
        original_messages.as_slice(),
        "originals unchanged"
    );
    // Overlapping ranges are refused.
    assert!(
        svc.summary_save(chat.id(), &ids[0], &ids[3], "x", "qwen3:8b")
            .is_err()
    );

    // 3. The next request sends the summary instead of the covered messages.
    let estimate = svc.estimate(Some(chat.id()), "qwen3:8b", "", &[]).unwrap();
    assert_eq!(estimate["excluded"], 2);
    assert_eq!(estimate["summaries"][0]["id"], summary_id);
    let (sink, rx) = channel();
    svc.send(Some(chat.id()), "GAMMA question", "qwen3:8b", sink)
        .unwrap();
    let answered = until_saved(&rx);
    let body = fake.chat_bodies().pop().unwrap();
    let text = body["messages"].to_string();
    assert!(text.contains("ALPHA was discussed (edited)."));
    assert!(text.contains("[Summary of earlier messages 1–2"));
    assert!(!text.contains("ALPHA question") && !text.contains("ALPHA answer"));
    assert!(text.contains("BETA question") && text.contains("GAMMA question"));
    // "What was sent" lists the summary and the excluded messages, and rebuilds the body.
    let message = &answered.last().unwrap()["message"];
    let record = &message["request"];
    assert_eq!(record["summaries"][0]["id"], summary_id);
    assert_eq!(
        record["summaries"][0]["text"],
        "ALPHA was discussed (edited)."
    );
    let reply_id = message["id"].as_str().unwrap();
    let rebuilt = svc.request_body(chat.id(), reply_id).unwrap();
    assert_eq!(rebuilt["exact"], true, "{rebuilt}");
    let rebuilt_body: Value =
        serde_json::from_str(rebuilt["rounds"][0]["json"].as_str().unwrap()).unwrap();
    assert_eq!(rebuilt_body, body);
    assert_eq!(rebuilt["messages"][0]["summarised"], summary_id.as_str());
    assert!(
        rebuilt["messages"][0]["skipped"]
            .as_str()
            .unwrap()
            .contains("summary of messages 1–2")
    );
    assert!(rebuilt["messages"][2].get("summarised").is_none());

    // 4. Undo: the originals are sent again, and the old reply's record still rebuilds. On
    // disk the messages are identical and the key is gone; `updatedAt` moves on, as with any
    // saved change (not byte-identical, by design: the store owns `updatedAt`).
    let before_undo = svc.store().get(chat.id()).unwrap().unwrap();
    let undone = svc.summary_remove(chat.id(), &summary_id).unwrap();
    let after_undo = svc.store().get(chat.id()).unwrap().unwrap();
    assert_eq!(
        after_undo.messages(),
        before_undo.messages(),
        "messages identical"
    );
    assert!(after_undo.get("summaries").is_none());
    assert!(
        after_undo.updated_at() >= before_undo.updated_at(),
        "updatedAt changes"
    );
    assert_eq!(undone["active"], json!([]));
    assert!(svc.summary_remove(chat.id(), &summary_id).is_err());
    let (sink, rx) = channel();
    svc.send(Some(chat.id()), "DELTA question", "qwen3:8b", sink)
        .unwrap();
    until_saved(&rx);
    let body = fake.chat_bodies().pop().unwrap().to_string();
    assert!(body.contains("ALPHA question") && !body.contains("[Summary of earlier"));
    let again = svc.request_body(chat.id(), reply_id).unwrap();
    assert_eq!(again["exact"], true, "{again}");
    let stored = svc.store().get(chat.id()).unwrap().unwrap();
    assert!(stored.get("summaries").is_none(), "undo removes the key");
    assert_eq!(&stored.messages()[..4], original_messages.as_slice());
    let compactions = kinds(&svc)
        .into_iter()
        .filter(|k| *k == EventKind::Compaction)
        .count();
    assert_eq!(compactions, 4, "started, ready, saved, removed");
}

#[test]
fn a_summary_request_that_does_not_fit_says_to_pick_fewer_messages() {
    let fake = context_fake(30);
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let chat = seeded(
        &svc,
        vec![user(&"long question ".repeat(40)), reply("short answer")],
    );
    let ids: Vec<String> = chat.messages().iter().map(|m| m.id().to_owned()).collect();
    let error = svc
        .summarise(chat.id(), &ids[0], &ids[1], "qwen3:8b")
        .unwrap_err();
    assert!(error.contains("Pick fewer messages"), "{error}");
    assert!(!svc.is_busy(chat.id()));
}

#[test]
fn summary_input_is_checked() {
    let fake = context_fake(100_000);
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let chat = seeded(&svc, vec![user("q"), reply("a")]);
    let ids: Vec<String> = chat.messages().iter().map(|m| m.id().to_owned()).collect();
    assert!(
        svc.summary_save(chat.id(), &ids[0], &ids[1], "   ", "m")
            .is_err()
    );
    assert!(
        svc.summary_save(chat.id(), &ids[0], &ids[1], &"x".repeat(20_001), "m")
            .is_err()
    );
    assert!(
        svc.summary_save(chat.id(), "nope", &ids[1], "x", "m")
            .is_err()
    );
    assert!(
        svc.summary_save(chat.id(), &ids[0], &ids[1], "x", "../bad")
            .is_err()
    );
    assert!(svc.summary_remove(chat.id(), "../x").is_err());
    assert!(svc.summary_save("bad", &ids[0], &ids[1], "x", "m").is_err());
}

#[test]
fn the_capability_check_still_sees_every_request() {
    // A model without tools in Developer mode is a normal chat: no tools in the body.
    let fake = FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply_with(&["completion"])),
        "/api/chat" => streamed(s, &req.body, "ok"),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let estimate = svc.estimate(None, "plain:1b", "hello", &[]).unwrap();
    assert_eq!(estimate["estimate"]["parts"]["tools"], 0);
}

/// S2b × S5: every permission decision reaches the event log as decision, tool and profile,
/// never the call's arguments (a path) or anything the model wrote.
#[test]
fn permission_decisions_reach_the_event_log_without_paths_or_content() {
    let fake = FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/chat" => {
            stream_head(s);
            let call = |name: &str| {
                json!({"message": {"role": "assistant", "content": "", "tool_calls": [
                    {"function": {"name": name, "arguments": {"path": "C:/secret/diary.txt"}}}
                ]}})
            };
            chunk_line(s, call("read_file")).unwrap();
            chunk_line(s, call("read the C:/secret file now")).unwrap();
            chunk_line(s, done_line_for(&req.body)).unwrap();
            end_chunks(s);
        }
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let (sink, rx) = channel();
    svc.send(None, "Read my diary", "qwen3:8b", sink).unwrap();
    until_saved(&rx);
    let (events, _) = svc.events().list(None);
    let decisions: Vec<&str> = events
        .iter()
        .filter(|e| e.kind == EventKind::PermissionDecision)
        .map(|e| e.text.as_str())
        .collect();
    assert_eq!(decisions.len(), 2, "one event per call: {decisions:?}");
    assert!(
        decisions[0].starts_with("Denied read_file under the chatOnly profile ("),
        "{decisions:?}"
    );
    assert!(
        decisions[1].contains("a tool with an unusual name"),
        "{decisions:?}"
    );
    for text in &decisions {
        assert!(!text.contains("secret") && !text.contains("diary") && !text.contains("C:/"));
    }
    assert_eq!(
        serde_json::to_value(EventKind::PermissionDecision).unwrap(),
        "permission_decision"
    );
}

#[test]
fn developer_token_audit_by_effort() {
    use crate::dev::effort::Effort;
    let fake = context_fake(100_000);
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let (mut setup, _) = svc.resolve_model("qwen3:8b").unwrap();
    setup.developer = true;
    setup.edits = true;
    setup.commands = true;
    setup.folders = vec!["workspace".into()];
    for effort in Effort::ALL {
        setup.agent = effort.bundle(&setup.settings, &setup.details.name, &setup.tools);
        setup.max_lookups = setup.agent.lookups;
        let skills = svc.skills_for(&setup, "", None).unwrap();
        let prompt = super::request::developer_lines(&setup, false);
        let request = super::request::build_request(
            svc.provider.as_ref(),
            &setup,
            &[],
            &prompt,
            &skills,
            &[],
            &[],
            true,
            true,
            true,
            false,
            0,
        )
        .unwrap();
        let sizes = crate::chat::context::measure(&request, 0, 0);
        assert!(prompt.contains("Each change may need approval."));
        println!(
            "{}: instructions {} chars, tools {} chars",
            effort.id(),
            sizes.system,
            sizes.tools
        );
        assert_eq!(request["tools"].as_array().unwrap().len(), 10);
        assert!(sizes.system < 1399);
        assert!(sizes.tools < 4139);
    }
}

#[test]
fn compact_now_respects_recent_turns_and_works_with_automatic_compaction_disabled() {
    let fake = context_fake(8192);
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    svc.settings_store()
        .update(|s| s.set("autoCompact", false))
        .unwrap();
    let oldest = "First question details. ".repeat(1050);
    let chat = seeded(
        &svc,
        vec![
            user(&oldest),
            reply("First answer"),
            user("Second question"),
            reply("Second answer"),
            user("Third question"),
            reply("Third answer"),
        ],
    );
    let estimate = svc.estimate(Some(chat.id()), "qwen3:8b", "", &[]).unwrap();
    assert_eq!(estimate["canAutoCompact"], false);
    assert_eq!(estimate["canCompact"], true);
    let (sink, rx) = channel();
    svc.send(Some(chat.id()), "Fourth question", "qwen3:8b", sink)
        .unwrap();
    let events = until_saved(&rx);
    assert!(!types(&events).contains(&"compacting"));
    assert_eq!(fake.chat_bodies().len(), 1);
    let before = svc.store().get(chat.id()).unwrap().unwrap();
    let compacted = svc.compact_now(chat.id(), "qwen3:8b").unwrap();
    let after = svc.store().get(chat.id()).unwrap().unwrap();
    assert_eq!(after.messages(), before.messages());
    let summary = &compacted["active"][0];
    assert_eq!(summary["count"], 4);
    assert_eq!(summary["firstId"], chat.messages()[0].id());
    assert_eq!(summary["lastId"], chat.messages()[3].id());
    let summary_body = &fake.chat_bodies()[1];
    let transcript = summary_body["messages"][1]["content"].as_str().unwrap();
    assert!(!transcript.contains("Third question") && !transcript.contains("Fourth question"));
    assert_eq!(summary_body["truncate"], false);
    assert_eq!(summary_body["options"]["num_predict"], 384);
    svc.summary_remove(chat.id(), summary["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(
        svc.store().get(chat.id()).unwrap().unwrap().messages(),
        before.messages()
    );
}

#[test]
fn an_empty_automatic_summary_leaves_the_original_prompt_and_reports_the_skip() {
    let fake = FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/chat"
            if req.body["messages"][0]["content"] == crate::chat::context::COMPACT_INSTRUCTIONS =>
        {
            stream_head(s);
            chunk_line(s, done_line_for(&req.body)).unwrap();
            end_chunks(s);
        }
        "/api/chat" => streamed(s, &req.body, "The chat still works."),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let oldest = "Earlier details. ".repeat(1450);
    let chat = seeded(
        &svc,
        vec![
            user(&oldest),
            reply("First answer"),
            user(&"Two details. ".repeat(800)),
            reply("Second answer"),
            user("Three"),
            reply("Third answer"),
        ],
    );
    let (sink, rx) = channel();
    svc.send(Some(chat.id()), "Another question", "qwen3:8b", sink)
        .unwrap();
    let events = until_saved(&rx);
    let notices: Vec<_> = events
        .iter()
        .filter(|e| e["type"] == "compaction")
        .collect();
    assert_eq!(notices.len(), 1);
    assert!(
        notices[0]["note"]
            .as_str()
            .unwrap()
            .contains("empty summary")
    );
    let saved = &events.last().unwrap()["message"];
    assert_eq!(saved["compactionNote"], notices[0]["note"]);
    assert_eq!(saved["content"], "The chat still works.");
    assert!(saved["request"]["compaction"].is_null());
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[1]["messages"][0]["content"], oldest);
    assert_eq!(bodies[1]["truncate"], false);
    assert!(
        svc.store()
            .get(chat.id())
            .unwrap()
            .unwrap()
            .get("summaries")
            .is_none()
    );
    let estimate = svc
        .estimate(Some(chat.id()), "qwen3:8b", "Again", &[])
        .unwrap();
    assert_eq!(estimate["canAutoCompact"], false);
    assert_eq!(estimate["canCompact"], true);
    let (sink, rx) = channel();
    svc.send(Some(chat.id()), "Again", "qwen3:8b", sink)
        .unwrap();
    let events = until_saved(&rx);
    assert!(!types(&events).contains(&"compacting"));
    assert!(!types(&events).contains(&"compaction"));
    assert_eq!(fake.chat_bodies().len(), 3);

    svc.store()
        .update(chat.id(), |c| {
            c.messages_mut()[2] = user("Shorter second question");
            true
        })
        .unwrap();
    let (sink, rx) = channel();
    svc.send(
        Some(chat.id()),
        &"Added details. ".repeat(320),
        "qwen3:8b",
        sink,
    )
    .unwrap();
    assert!(types(&until_saved(&rx)).contains(&"compacting"));
    assert_eq!(fake.chat_bodies().len(), 5);
}

#[test]
fn over_limit_estimate_keeps_the_send_override_when_the_oldest_turn_cannot_fit() {
    let fake = context_fake(8192);
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let huge = "Large old turn. ".repeat(2500);
    let chat = seeded(
        &svc,
        vec![
            user(&huge),
            reply("One"),
            user("Two"),
            reply("Two"),
            user("Three"),
            reply("Three"),
        ],
    );
    let estimate = svc
        .estimate(Some(chat.id()), "qwen3:8b", "Next", &[])
        .unwrap();
    assert_eq!(estimate["estimate"]["level"], "over");
    assert_eq!(estimate["canAutoCompact"], false);
    assert_eq!(estimate["canCompact"], false);
    let (sink, rx) = channel();
    svc.send(Some(chat.id()), "Next", "qwen3:8b", sink).unwrap();
    let events = until_saved(&rx);
    assert!(!types(&events).contains(&"compacting"));
    assert_eq!(
        events.last().unwrap()["message"]["errorKind"],
        "context_overflow"
    );
    assert_eq!(fake.chat_bodies().len(), 1);
    assert_eq!(fake.chat_bodies()[0]["truncate"], false);
}

#[test]
fn compact_now_can_be_stopped_while_ollama_is_looking_up_the_model() {
    let (show_tx, show_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = std::sync::Mutex::new(release_rx);
    let fake = FakeOllama::start(move |req, s| {
        assert_eq!(req.path, "/api/show");
        show_tx.send(()).unwrap();
        if release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .is_ok()
        {
            json_reply(s, 200, &show_reply(false));
        }
    });
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let chat = seeded(
        &svc,
        vec![
            user(&"Old text. ".repeat(20)),
            reply("One"),
            user("Two"),
            reply("Two"),
            user("Three"),
            reply("Three"),
        ],
    );
    let result = std::thread::spawn({
        let svc = Arc::clone(&svc);
        let id = chat.id().to_owned();
        move || svc.compact_now(&id, "qwen3:8b")
    });
    show_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    let stopped = svc.stop(chat.id());
    assert!(stopped);
    assert!(result.join().unwrap().is_err());
    release_tx.send(()).unwrap();
    assert!(!svc.stop(chat.id()));
    assert!(fake.chat_bodies().is_empty());
    assert!(
        svc.store()
            .get(chat.id())
            .unwrap()
            .unwrap()
            .get("summaries")
            .is_none()
    );
}

#[test]
fn failed_and_cancelled_empty_replies_do_not_displace_complete_recent_turns() {
    let fake = context_fake(8192);
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let chat = seeded(
        &svc,
        vec![
            user(&"Old context. ".repeat(30)),
            reply("One"),
            user("Two"),
            reply("Two"),
            user("Three"),
            reply("Three"),
            user("Failure"),
            Message::assistant(AssistantReply {
                id: new_message_id(),
                error: Some("Failed".into()),
                ..AssistantReply::default()
            }),
            user("Cancelled"),
            Message::assistant(AssistantReply {
                id: new_message_id(),
                stopped: true,
                ..AssistantReply::default()
            }),
        ],
    );
    let result = svc.compact_now(chat.id(), "qwen3:8b").unwrap();
    assert_eq!(result["active"][0]["firstId"], chat.messages()[0].id());
    assert_eq!(result["active"][0]["lastId"], chat.messages()[1].id());
}

#[test]
fn automatic_compaction_waits_for_overflow_when_the_context_limit_is_assumed() {
    let loaded = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let report_loaded = Arc::clone(&loaded);
    let fake = FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/show" => {
            let mut details = show_reply(false);
            details.as_object_mut().unwrap().remove("parameters");
            json_reply(s, 200, &details);
        }
        "/api/ps" if report_loaded.load(Ordering::SeqCst) => json_reply(
            s,
            200,
            &json!({
                "models": [{"name": "qwen3:8b", "context_length": 4096}],
            }),
        ),
        "/api/ps" => json_reply(s, 200, &json!({"models": []})),
        "/api/chat" => streamed(s, &req.body, "Done."),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let chat = seeded(
        &svc,
        vec![
            user(&"Earlier context. ".repeat(560)),
            reply("One"),
            user("Two"),
            reply("Two"),
            user("Three"),
            reply("Three"),
        ],
    );
    let estimate = svc
        .estimate(Some(chat.id()), "qwen3:8b", "Next", &[])
        .unwrap();
    assert_eq!(estimate["estimate"]["source"], "default");
    assert_eq!(estimate["canCompact"], true);
    assert_eq!(estimate["canAutoCompact"], false);
    let (sink, rx) = channel();
    svc.send(Some(chat.id()), "Next", "qwen3:8b", sink).unwrap();
    let events = until_saved(&rx);
    assert!(!types(&events).contains(&"compacting"));
    assert_eq!(
        events.last().unwrap()["message"]["request"]["estimate"]["source"],
        "default"
    );
    loaded.store(true, Ordering::SeqCst);
    let estimate = svc
        .estimate(Some(chat.id()), "qwen3:8b", "Next", &[])
        .unwrap();
    assert_eq!(estimate["estimate"]["source"], "loaded");
    assert_eq!(estimate["estimate"]["effective"], 4096);
    assert_eq!(estimate["canAutoCompact"], true);
}

/// Review §4 (2026-12-17): only folders a reply can write count as busy for Settings › Data's
/// Undo cleanup. A Chat Only or read-only reply with workspace folders blocks nothing.
#[test]
fn only_folders_a_reply_can_write_block_undo_cleanup() {
    let fake = context_fake(100_000);
    let dir = TempDir::new();
    let svc = service_with(fake.addr, &dir, 1);
    let (mut setup, _) = svc.resolve_model("qwen3:8b").unwrap();
    setup.folders = vec!["C:/work".into(), "C:/notes".into()];
    // Chat Only: folders chosen, but no tools at all.
    (setup.developer, setup.reads, setup.edits, setup.commands) = (false, false, false, false);
    assert!(svc.writable_folders(&setup).is_empty());
    // Read-only: it can look, never change.
    (setup.developer, setup.reads) = (true, true);
    assert!(svc.writable_folders(&setup).is_empty());
    // Coding with write access: every folder it may change.
    (setup.edits, setup.commands) = (true, true);
    assert_eq!(svc.writable_folders(&setup), ["C:/work", "C:/notes"]);
}
