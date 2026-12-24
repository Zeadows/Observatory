//! Side chat against a scripted fake Ollama (never the real one), ported from LOCAL's
//! `tests/side-chat.test.js` plus stop, busy, usage and log checks.

use super::*;
use crate::test_support::{
    FakeOllama, TempDir, chunk_line, done_line, end_chunks, json_reply, show_reply, stream_head,
};
use observatory_chats::{AssistantReply, Message, new_message_id};
use observatory_ollama::RetryPolicy;
use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const FIXTURE_MODEL: &str = "qwen3:8b";

fn answer(s: &mut TcpStream, text: &str) {
    stream_head(s);
    let _ = chunk_line(
        s,
        json!({"message": {"role": "assistant", "content": text}}),
    );
    let _ = chunk_line(s, done_line());
    end_chunks(s);
}

/// A fake that answers every chat with "Side answer" (or hangs with `hang`).
fn fake(hang: bool) -> FakeOllama {
    FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/tags" => json_reply(s, 200, &json!({"models": [{"name": FIXTURE_MODEL}]})),
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/chat" if hang => {
            stream_head(s);
            let _ = chunk_line(
                s,
                json!({"message": {"role": "assistant", "content": "Partial"}}),
            );
            let until = Instant::now() + Duration::from_secs(5);
            while Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        "/api/chat" => answer(s, "Side answer"),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

fn config() -> StreamConfig {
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
    }
}

fn service(fake: &FakeOllama, dir: &TempDir) -> Arc<SideChatService> {
    Arc::new(
        SideChatService::new(
            &dir.0,
            Arc::new(SettingsStore::open(&dir.0).unwrap()),
            OllamaClient::new(fake.addr).unwrap(),
            config(),
        )
        .unwrap(),
    )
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

/// Every event up to and including `done`.
fn until_done(rx: &Receiver<Value>) -> Vec<Value> {
    let mut events = Vec::new();
    loop {
        let e = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("an event within 10 s");
        let last = e["type"] == "done";
        events.push(e);
        if last {
            return events;
        }
    }
}

fn ask(svc: &Arc<SideChatService>, messages: Value, main: Option<&str>) -> Vec<Value> {
    let (sink, rx) = channel();
    let shown = svc.destination().unwrap();
    assert_eq!(shown.error, None);
    svc.send(&messages, main, &shown.destination, sink).unwrap();
    until_done(&rx)
}

/// Stage 7: the side chat with your own server's model as the default.
#[test]
fn a_compatible_server_answers_the_side_chat() {
    let local = fake(false);
    let server = FakeOllama::start(|req, s| match req.path.as_str() {
        "/v1/models" => json_reply(s, 200, &json!({"data": [{"id": "sample"}]})),
        "/v1/chat/completions" => crate::test_support::sse_reply(
            s,
            &[json!({"choices": [{"delta": {"content": "Aside"}, "finish_reason": "stop"}]})],
        ),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let origin = format!("http://{}", server.addr);
    let settings = remote_ollama::save_server(&svc.settings, &json!({"address": origin}), |_| {
        panic!("loopback prompted")
    })
    .unwrap();
    let config = remote_ollama::Config::of(remote_ollama::Kind::Compatible, &settings).unwrap();
    let id = remote_ollama::remote_catalog(&svc.settings, &config).unwrap()[0]
        .id
        .clone();
    svc.settings.update(|s| s.set("model", id)).unwrap();
    let events = ask(
        &svc,
        json!([{ "role": "user", "content": "A side question" }]),
        None,
    );
    assert!(
        Value::from(events).to_string().contains("Aside"),
        "the server's answer reaches the page"
    );
    let sent = server.bodies("/v1/chat/completions");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["model"], "sample");
    assert!(sent[0].get("options").is_none() && sent[0].get("think").is_none());
    assert!(local.chat_bodies().is_empty());
}

#[test]
fn a_send_is_bound_to_both_the_shown_model_and_machine() {
    let local = fake(false);
    let remote = fake(false);
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let question = json!([{ "role": "user", "content": "Private side question" }]);
    let local_route = svc.destination().unwrap().destination;
    let refuse = |shown| {
        let (sink, rx) = channel();
        assert_eq!(
            svc.send(&question, None, shown, sink).unwrap_err(),
            DESTINATION_CHANGED,
        );
        assert!(rx.try_recv().is_err());
        assert!(local.chat_bodies().is_empty());
        assert!(remote.chat_bodies().is_empty());
    };

    // A default model change on the same machine needs a new Send.
    svc.settings
        .update(|settings| settings.set("model", "another:latest"))
        .unwrap();
    refuse(&local_route);

    let origin = format!("http://{}", remote.addr);
    let settings = remote_ollama::save(&svc.settings, &json!({"address": origin}), |_| {
        panic!("loopback prompted")
    })
    .unwrap();
    let catalog = remote_ollama::remote_catalog(
        &svc.settings,
        &remote_ollama::Config::read(&settings).unwrap(),
    )
    .unwrap();
    svc.settings
        .update(|settings| settings.set("model", catalog[0].id.clone()))
        .unwrap();
    // Both servers have the same wire model name.
    refuse(&local_route);
    let mut remote_route = svc.destination().unwrap().destination;
    assert_eq!(remote_route.origin, origin);
    remote_route.origin.clone_from(&local_route.origin);
    refuse(&remote_route);

    let events = ask(&svc, question, None);
    assert_eq!(events[0]["destination"], origin);
    assert!(local.chat_bodies().is_empty());
    assert_eq!(
        contents(&sent(&remote)).last().unwrap(),
        "Private side question"
    );
}

/// The messages of the last `/api/chat` request.
fn sent(fake: &FakeOllama) -> Vec<Value> {
    fake.chat_bodies().last().unwrap()["messages"]
        .as_array()
        .unwrap()
        .clone()
}

fn contents(messages: &[Value]) -> Vec<String> {
    messages
        .iter()
        .map(|m| m["content"].as_str().unwrap().to_owned())
        .collect()
}

/// Every file under `dir` with its bytes.
fn tree(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
            } else {
                out.push((
                    e.path().display().to_string(),
                    std::fs::read(e.path()).unwrap(),
                ));
            }
        }
    }
    out.sort();
    out
}

fn main_chat(dir: &TempDir, messages: Vec<Message>) -> String {
    let store = ChatStore::open(&dir.0).unwrap();
    let chat = store.create("qwen3:8b").unwrap();
    store
        .update(chat.id(), |c| {
            c.messages_mut().extend(messages);
            true
        })
        .unwrap();
    chat.id().to_owned()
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

#[test]
fn answers_without_saving_anything() {
    let fake = fake(false);
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let before = tree(&dir.0);
    let events = ask(
        &svc,
        json!([{ "role": "user", "content": "quick one" }]),
        None,
    );
    assert_eq!(events[0]["type"], "start");
    assert_eq!(events[0]["sawMainChat"], Value::Null);
    let done = events.last().unwrap();
    assert_eq!(done["message"]["content"], "Side answer");
    assert_eq!(done["message"]["sawMainChat"], Value::Null);
    assert_eq!(done["message"]["stopped"], false);
    assert_eq!(done["message"]["error"], Value::Null);
    // LOCAL's stored stats keys, then the context limit (the model's num_ctx 8192).
    assert_eq!(done["message"]["stats"]["promptTokens"], 12);
    assert_eq!(done["message"]["stats"]["outputTokens"], 50);
    assert_eq!(done["message"]["stats"]["contextLimit"], 8192);
    assert_eq!(tree(&dir.0), before, "nothing is written");
    let body = fake.chat_bodies().last().unwrap().clone();
    assert!(body.get("tools").is_none(), "no tools, ever");
    let messages = sent(&fake);
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[0]["content"], INTRO_ALONE);
    assert_eq!(contents(&messages[1..]), ["quick one"]);
}

#[test]
fn the_owners_instructions_come_before_the_intro() {
    let fake = fake(false);
    let dir = TempDir::new();
    let settings = SettingsStore::open(&dir.0).unwrap();
    settings
        .update(|s| s.set("systemPrompt", "  Answer in French.  "))
        .unwrap();
    let svc = service(&fake, &dir);
    ask(&svc, json!([{ "role": "user", "content": "hi" }]), None);
    assert_eq!(
        sent(&fake)[0]["content"],
        format!("Answer in French.\n\n{INTRO_ALONE}")
    );
}

#[test]
fn can_see_main_chat_adds_a_copy_and_the_main_chat_is_unchanged() {
    let fake = fake(false);
    let dir = TempDir::new();
    let id = main_chat(
        &dir,
        vec![
            Message::user("my cat is called Biscuit", Vec::new()),
            reply("Main reply"),
        ],
    );
    let svc = service(&fake, &dir);
    let before = tree(&dir.0);
    let events = ask(
        &svc,
        json!([
            { "role": "user", "content": "earlier side question" },
            { "role": "assistant", "content": "earlier side answer" },
            { "role": "user", "content": "what is my cat called?" },
        ]),
        Some(&id),
    );
    let saw = json!({ "included": 2, "total": 2, "leftOut": 0, "choose": null });
    assert_eq!(events[0]["sawMainChat"], saw);
    assert_eq!(events.last().unwrap()["message"]["sawMainChat"], saw);
    let messages = sent(&fake);
    assert_eq!(messages[0]["content"], INTRO_WITH_MAIN);
    assert_eq!(
        contents(&messages[1..]),
        [
            "my cat is called Biscuit",
            "Main reply",
            DIVIDER,
            "Understood.",
            "earlier side question",
            "earlier side answer",
            "what is my cat called?",
        ]
    );
    assert_eq!(tree(&dir.0), before, "the main chat is unchanged");
}

#[test]
fn the_copy_names_attached_files_but_never_includes_their_text() {
    let fake = fake(false);
    let dir = TempDir::new();
    let attachments = vec![
        JsonValue::parse(
            r#"{"id":"aaaaaaaaaaaaaaaaaaaaaaaa","name":"book.txt","kind":"text","chars":45000}"#,
        )
        .unwrap(),
        JsonValue::parse(
            r#"{"id":"bbbbbbbbbbbbbbbbbbbbbbbb","name":"paper.pdf","kind":"pdf","pages":12}"#,
        )
        .unwrap(),
    ];
    let id = main_chat(
        &dir,
        vec![
            Message::user("summarise this", attachments),
            reply(""), // a stopped reply with no text is left out
        ],
    );
    let svc = service(&fake, &dir);
    let events = ask(
        &svc,
        json!([{ "role": "user", "content": "what did I ask?" }]),
        Some(&id),
    );
    assert_eq!(
        events[0]["sawMainChat"],
        json!({ "included": 1, "total": 1, "leftOut": 0, "choose": null })
    );
    let all = contents(&sent(&fake)).join("\n");
    assert!(all.contains(
        "[Attached: book.txt (text), paper.pdf (PDF, 12 pages). Their contents are not included here.]\nsummarise this"
    ));
}

#[test]
fn a_long_main_chat_is_trimmed_to_the_newest_messages_that_fit() {
    let fake = fake(false);
    let dir = TempDir::new();
    let filler = "x".repeat(6000);
    let mut messages = Vec::new();
    for i in 0..6 {
        messages.push(Message::user(&format!("message {i} {filler}"), Vec::new()));
        messages.push(reply(&format!("reply {i}")));
    }
    let id = main_chat(&dir, messages);
    let svc = service(&fake, &dir);
    let events = ask(
        &svc,
        json!([{ "role": "user", "content": "latest?" }]),
        Some(&id),
    );
    let saw = &events[0]["sawMainChat"];
    assert_eq!(saw["total"], 12);
    let included = saw["included"].as_u64().unwrap();
    assert!(included > 0 && included < 12, "{saw}");
    let sent = contents(&sent(&fake));
    assert!(sent.iter().any(|c| c == "reply 5"), "the newest is kept");
    assert!(
        !sent.iter().any(|c| c.starts_with("message 0 ")),
        "the oldest is dropped"
    );
    let chars: usize = sent.iter().map(|c| c.len()).sum();
    assert!(chars / 4 < (8192.0 * 0.6) as usize, "copy too big: {chars}");
}

#[test]
fn input_is_checked_with_locals_wording() {
    let fake = fake(false);
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let shown = svc.destination().unwrap().destination;
    let err = |messages: Value, main: Option<&str>| {
        let (sink, _rx) = channel();
        svc.send(&messages, main, &shown, sink).unwrap_err()
    };
    let too_many: Vec<Value> = (0..=MAX_SIDE_MESSAGES)
        .map(|_| json!({"role": "user", "content": "x"}))
        .collect();
    assert_eq!(err(json!([]), None), "messages must be a list of 1 to 60");
    assert_eq!(
        err(Value::Array(too_many), None),
        "messages must be a list of 1 to 60"
    );
    assert_eq!(err(json!("hi"), None), "messages must be a list of 1 to 60");
    assert_eq!(
        err(json!([{ "role": "system", "content": "x" }]), None),
        "Each message needs role user or assistant"
    );
    assert_eq!(
        err(json!([{ "role": "assistant", "content": "x" }]), None),
        "The last message must be your question"
    );
    assert_eq!(
        err(
            json!([{ "role": "user", "content": "x", "tools": [] }]),
            None
        ),
        "Unknown field: tools"
    );
    assert_eq!(
        err(json!([{ "role": "user", "content": "   " }]), None),
        "Message is empty"
    );
    assert_eq!(
        err(json!([{ "role": "user" }]), None),
        "Message must be text"
    );
    assert_eq!(
        err(
            json!([{ "role": "user", "content": "x".repeat(MAX_MESSAGE_CHARS + 1) }]),
            None
        ),
        "Message is too long (max 200000 characters)"
    );
    let ok = json!([{ "role": "user", "content": "x" }]);
    assert_eq!(err(ok.clone(), Some("../../etc")), "Invalid chat id");
    assert_eq!(
        err(ok, Some("aaaaaaaaaaaaaaaaaaaaaaaa")),
        "Main chat not found"
    );
    assert!(fake.chat_bodies().is_empty(), "nothing reached the model");
}

#[test]
fn stop_keeps_the_partial_reply_one_at_a_time_and_counted_only_when_finished() {
    let fake = fake(true);
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let shown = svc.destination().unwrap().destination;
    let (sink, rx) = channel();
    svc.send(
        &json!([{ "role": "user", "content": "long one" }]),
        None,
        &shown,
        sink,
    )
    .unwrap();
    assert!(svc.is_busy());
    // A second question while the first is written is refused.
    let (sink2, _rx2) = channel();
    assert_eq!(
        svc.send(
            &json!([{ "role": "user", "content": "again" }]),
            None,
            &shown,
            sink2
        )
        .unwrap_err(),
        BUSY
    );
    // Wait for the partial text, then stop.
    loop {
        let e = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        if e["type"] == "text_delta" {
            break;
        }
    }
    assert!(svc.stop());
    let events = until_done(&rx);
    let done = events.last().unwrap();
    assert_eq!(done["message"]["content"], "Partial");
    assert_eq!(done["message"]["stopped"], true);
    assert_eq!(done["message"]["stats"], Value::Null);
    assert!(!svc.is_busy());
    assert!(!svc.stop(), "nothing left to stop");
    assert!(svc.tally().1.is_empty(), "a stopped reply has no counts");
}

#[test]
fn finished_side_replies_are_counted_in_memory_and_logged_without_text() {
    let fake = fake(false);
    let dir = TempDir::new();
    let log_dir = TempDir::new();
    let log = crate::applog::Logger::open(&log_dir.0).unwrap();
    let svc = Arc::new(
        SideChatService::new(
            &dir.0,
            Arc::new(SettingsStore::open(&dir.0).unwrap()),
            OllamaClient::new(fake.addr).unwrap(),
            config(),
        )
        .unwrap()
        .with_logger(Arc::clone(&log)),
    );
    for _ in 0..2 {
        ask(
            &svc,
            json!([{ "role": "user", "content": "secret side question" }]),
            None,
        );
    }
    let (since, tally) = svc.tally();
    assert!(since.ends_with('Z'));
    let model = FIXTURE_MODEL;
    assert_eq!(
        tally[model],
        SideTally {
            replies: 2,
            prompt_tokens: 24,
            output_tokens: 100,
            eval_ms: 2000,
        }
    );
    let text = std::fs::read_to_string(log.file(0)).unwrap();
    assert!(text.contains(&format!("side chat turn: model={model} finish=Completed")));
    assert!(!text.contains("secret side question"));
    assert!(!text.contains("Side answer"));
}

/// `/api/show` for a model that sets no `num_ctx` of its own (trained for 40,960).
fn show_without_num_ctx() -> Value {
    let mut show = show_reply(false);
    show["parameters"] = json!("stop \"<|im_end|>\"");
    show
}

/// A fake whose model sets no context; `/api/ps` reports `loaded_ctx` for it when given.
fn fake_without_num_ctx(loaded_ctx: Option<u64>) -> FakeOllama {
    FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/tags" => json_reply(s, 200, &json!({"models": [{"name": FIXTURE_MODEL}]})),
        "/api/show" => json_reply(s, 200, &show_without_num_ctx()),
        "/api/ps" => {
            let models = loaded_ctx.map_or_else(Vec::new, |n| {
                vec![json!({"name": FIXTURE_MODEL, "context_length": n})]
            });
            json_reply(s, 200, &json!({ "models": models }));
        }
        "/api/chat" => answer(s, "Side answer"),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

/// Six 6,000-character questions with short replies; returns the main chat's id.
fn long_main_chat(dir: &TempDir) -> String {
    let filler = "x".repeat(6000);
    let mut messages = Vec::new();
    for i in 0..6 {
        messages.push(Message::user(&format!("message {i} {filler}"), Vec::new()));
        messages.push(reply(&format!("reply {i}")));
    }
    main_chat(dir, messages)
}

#[test]
fn the_copy_is_sized_by_the_effective_context_never_a_guess_or_the_trained_length() {
    // Nothing sets the context and nothing is loaded: Ollama's 4096, not LOCAL's 8192 guess
    // and not the 40,960 the model was trained for. Half of it (2,048 tokens, ~8,192
    // characters) is the copy's budget: the newest question with the replies on either side
    // of it (3 messages); the old 8192 guess would have copied 5.
    let fake = fake_without_num_ctx(None);
    let dir = TempDir::new();
    let id = long_main_chat(&dir);
    let svc = service(&fake, &dir);
    let question = json!([{ "role": "user", "content": "latest?" }]);
    let events = ask(&svc, question.clone(), Some(&id));
    let done = events.last().unwrap();
    assert_eq!(done["message"]["stats"]["contextLimit"], 4096, "{done}");
    assert_eq!(events[0]["sawMainChat"]["included"], 3, "{}", events[0]);
    let chars: usize = contents(&sent(&fake)).iter().map(|c| c.len()).sum();
    assert!(
        chars / 4 <= 4096 / 2 + 200,
        "copy too big for 4096: {chars}"
    );

    // The model is loaded with a bigger context: that is what it really has, so all of it fits.
    let fake = fake_without_num_ctx(Some(32768));
    let svc = service(&fake, &dir);
    let events = ask(&svc, question, Some(&id));
    let done = events.last().unwrap();
    assert_eq!(done["message"]["stats"]["contextLimit"], 32768, "{done}");
    assert_eq!(events[0]["sawMainChat"]["included"], 12, "{}", events[0]);
}

#[test]
fn a_side_question_that_does_not_fit_says_so_in_side_chat_words() {
    let fake = FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/tags" => json_reply(s, 200, &json!({"models": [{"name": FIXTURE_MODEL}]})),
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/chat" => json_reply(
            s,
            400,
            &json!({"error": "request (9500 tokens) exceeds the available context size (8192 tokens), try increasing it"}),
        ),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let events = ask(&svc, json!([{ "role": "user", "content": "big?" }]), None);
    let error = events.last().unwrap()["message"]["error"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        error.starts_with("This side question doesn't fit the model's memory."),
        "{error}"
    );
    assert!(
        error.contains("about 9,500 tokens") && error.contains("room for 8,192"),
        "{error}"
    );
    assert!(error.contains("Nothing was cut"), "{error}");
    // Not the main chat's actions, which the side chat does not have.
    assert!(
        !error.contains("Summarise") && !error.contains("new chat"),
        "{error}"
    );
    // Never retried: a refusal is not a temporary failure.
    assert_eq!(fake.chat_bodies().len(), 1);
}

#[test]
fn game_mode_activated_at_side_chat_start_refuses_inference_and_clears_running() {
    use crate::game_mode::{GameMode, Status};
    let fake = fake(false);
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let game = Arc::new(GameMode::default());
    svc.game.set(game.clone()).ok().unwrap();
    let (mut sink, rx) = channel();
    let started_game = game.clone();
    let question = json!([{"role": "user", "content": "Hello"}]);
    let shown = svc.destination().unwrap().destination;
    svc.send(
        &question,
        None,
        &shown,
        Box::new(move |event| {
            if event["type"] == "start" {
                started_game.set_test_status(Status::Active);
            }
            sink(event);
        }),
    )
    .unwrap();
    let events = until_done(&rx);
    assert_eq!(events.last().unwrap()["message"]["error"], GAME_ACTIVE);
    assert!(fake.chat_bodies().is_empty());
    game.set_test_status(Status::Ready);
    let events = ask(&svc, question, None);
    assert_eq!(events.last().unwrap()["message"]["content"], "Side answer");
}

/// A chat file edited by hand can hold a workflow's reply without text.
#[test]
fn an_empty_reply_from_a_workflow_is_left_out_like_any_other() {
    let fake = fake(false);
    let dir = TempDir::new();
    let from_workflow = |content: &str| {
        let mut m = reply(content);
        let mut mark = observatory_chats::JsonObject::new();
        mark.insert("name", "Weekly");
        m.set("fromWorkflow", mark);
        m
    };
    let messages = vec![from_workflow(""), from_workflow("Owls"), from_workflow("")];
    let id = main_chat(&dir, messages);
    let svc = service(&fake, &dir);
    let chat = svc.chats.get(&id).unwrap().unwrap();
    assert_eq!(main_chat_copy(&chat, 0).len(), 1);
    assert_eq!(main_chat_ids(&chat, 0), [chat.messages()[1].id()]);
    let question = json!([{ "role": "user", "content": "hi" }]);
    let events = ask(&svc, question, Some(&id));
    assert_eq!(events[0]["sawMainChat"]["included"], 1);
    assert_eq!(events.last().unwrap()["message"]["content"], "Side answer");
    assert!(contents(&sent(&fake))[1].contains("Owls"));
}
