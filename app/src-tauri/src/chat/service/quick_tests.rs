//! S18a: quick asks against a fake Ollama: one chat a day, each question fresh, chat only, and
//! never another computer.

use super::*;
use crate::remote_ollama::Kind;
use crate::test_support::{
    FakeOllama, TempDir, both_kinds, connect_elsewhere, json_reply, show_reply, stream_lines,
};
use observatory_ollama::RetryPolicy;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

const DAY: &str = "2026-12-24";
const MODEL: &str = "qwen3:8b";

fn server(reply: &'static str) -> FakeOllama {
    FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/version" => json_reply(s, 200, &json!({"version": "0.13.0"})),
        "/api/tags" => json_reply(
            s,
            200,
            &json!({"models": [{"name": "nomic-embed-text"}, {"name": MODEL}, {"name": "gemma3:4b"}]}),
        ),
        "/api/show" => {
            let mut show = show_reply(false);
            show["capabilities"] = if req.body["model"] == "nomic-embed-text" {
                json!(["embedding"])
            } else {
                json!(["completion", "tools"])
            };
            json_reply(s, 200, &show)
        }
        "/api/chat" => stream_lines(
            s,
            &[json!({"message": {"role": "assistant", "content": reply}})],
        ),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

fn service(local: &FakeOllama, dir: &TempDir) -> Arc<ChatService> {
    Arc::new(ChatService::new(
        ChatStore::open(&dir.0).unwrap(),
        Arc::new(SettingsStore::open(&dir.0).unwrap()),
        OllamaClient::new(local.addr).unwrap(),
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

fn channel() -> (Sink, Receiver<Value>) {
    let (tx, rx) = mpsc::channel();
    (
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
        rx,
    )
}

fn until_saved(rx: &Receiver<Value>) -> Value {
    loop {
        let event = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("an event within 10 s");
        if event["type"] == "saved" {
            return event["message"].clone();
        }
    }
}

/// The busy mark goes just after `saved`.
fn idle(svc: &ChatService) {
    for _ in 0..500 {
        if !svc.any_busy() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("a reply is still running");
}

fn ask(
    svc: &Arc<ChatService>,
    text: &str,
    day: &str,
    follow: Option<&str>,
) -> Result<(String, Value), String> {
    let (sink, rx) = channel();
    let start = svc.quick_ask(text, MODEL, day, follow, sink)?;
    let id = start["chat"]["id"].as_str().unwrap().to_owned();
    let reply = until_saved(&rx);
    idle(svc);
    Ok((id, reply))
}

fn last_body(fake: &FakeOllama) -> Value {
    fake.chat_bodies().last().unwrap().clone()
}

#[test]
fn a_days_questions_share_one_ordinary_chat() {
    let fake = server("An answer");
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let (id, _) = ask(&svc, "What is a crate?", DAY, None).unwrap();
    let (again, _) = ask(&svc, "What is a module?", DAY, None).unwrap();
    assert_eq!(id, again, "the same day, the same chat");
    let list = svc.list(None).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].title, "Quick asks, 24 December 2026");
    assert_eq!(list[0].message_count, 4);
    assert_eq!(svc.list(Some("module")).unwrap().len(), 1, "searchable");

    let (tomorrow, _) = ask(&svc, "Good morning", "2026-12-25", None).unwrap();
    assert_ne!(tomorrow, id);
    assert_eq!(svc.list(None).unwrap().len(), 2);

    // A restart finds the day's chat again; a deleted one is replaced.
    let svc = service(&fake, &dir);
    assert_eq!(
        ask(&svc, "Still there?", "2026-12-25", None).unwrap().0,
        tomorrow
    );
    assert!(svc.delete(&tomorrow).unwrap());
    let (new, _) = ask(&svc, "And now?", "2026-12-25", None).unwrap();
    assert_ne!(new, tomorrow);
}

#[test]
fn a_new_question_starts_fresh_and_a_follow_up_does_not() {
    let fake = server("BLUE-ANSWER");
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let (id, _) = ask(&svc, "First FIRST-Q", DAY, None).unwrap();
    let (_, reply) = ask(&svc, "Second SECOND-Q", DAY, None).unwrap();
    let sent = last_body(&fake)["messages"].to_string();
    assert!(sent.contains("SECOND-Q"));
    assert!(
        !sent.contains("FIRST-Q") && !sent.contains("BLUE-ANSWER"),
        "{sent}"
    );
    // "What was sent" says what was left out and why, and rebuilds the same request.
    assert_eq!(reply["request"]["historyChoice"]["choice"], "quick");
    assert_eq!(reply["request"]["historyChoice"]["withheld"], 2);
    let shown = svc
        .request_body(&id, reply["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(shown["exact"], true, "{shown}");
    assert!(
        shown["messages"][0]["skipped"]
            .as_str()
            .unwrap()
            .contains("quick ask")
    );

    let (_, _) = ask(&svc, "Third THIRD-Q", DAY, Some(&id)).unwrap();
    let sent = last_body(&fake)["messages"].to_string();
    assert!(sent.contains("SECOND-Q") && sent.contains("BLUE-ANSWER") && sent.contains("THIRD-Q"));
    assert!(!sent.contains("FIRST-Q"));

    // Carried on in the window: from the last quick ask, not from the start of the day.
    let (sink, rx) = channel();
    svc.send(Some(&id), "Fourth", MODEL, sink).unwrap();
    until_saved(&rx);
    idle(&svc);
    let sent = last_body(&fake)["messages"].to_string();
    assert!(sent.contains("THIRD-Q") && !sent.contains("FIRST-Q"));

    // An edited quick ask is still one.
    let second = svc.get(&id).unwrap()["chat"]["messages"][2]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (sink, rx) = channel();
    svc.edit(&id, &second, "Second EDITED", MODEL, sink)
        .unwrap();
    until_saved(&rx);
    idle(&svc);
    let sent = last_body(&fake)["messages"].to_string();
    assert!(
        sent.contains("EDITED") && !sent.contains("FIRST-Q"),
        "{sent}"
    );

    // Messages before a quick ask are not sent, so they can't be summarised either.
    let chat = svc.get(&id).unwrap()["chat"]["messages"].clone();
    let error = svc
        .summary_save(
            &id,
            chat[0]["id"].as_str().unwrap(),
            chat[1]["id"].as_str().unwrap(),
            "A summary",
            MODEL,
        )
        .unwrap_err();
    assert!(error.contains("quick ask"), "{error}");
}

#[test]
fn a_quick_ask_is_chat_only_whatever_the_settings_say() {
    let fake = server("Done");
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let work = TempDir::in_workspace();
    svc.settings
        .update(|s| {
            s.set("mode", "developer");
            s.set(
                "allowedFolders",
                vec![JsonValue::from(work.0.to_string_lossy().as_ref())],
            );
            s.set("systemPrompt", "Answer like a pirate.");
        })
        .unwrap();
    svc.settings
        .update(|s| {
            let mut effort = observatory_chats::JsonObject::new();
            effort.insert("next", "high");
            s.set(crate::dev::effort::CHATS_KEY, effort);
        })
        .unwrap();
    // The same message in a chat gets file tools, so the settings above do turn them on.
    let (sink, rx) = channel();
    let start = svc
        .send(None, "/help me", MODEL, sink)
        .err()
        .unwrap_or_default();
    assert!(start.contains("skill"), "{start}");
    let (sink, rx2) = channel();
    drop(rx);
    svc.send(None, "Look around", MODEL, sink).unwrap();
    until_saved(&rx2);
    idle(&svc);
    assert!(last_body(&fake)["tools"].is_array(), "tools in a chat");
    svc.settings
        .update(|s| {
            let mut effort = observatory_chats::JsonObject::new();
            effort.insert("next", "high");
            s.set(crate::dev::effort::CHATS_KEY, effort);
        })
        .unwrap();

    let (id, reply) = ask(&svc, "/help me", DAY, None).unwrap();
    let body = last_body(&fake);
    assert!(body.get("tools").is_none(), "{body}");
    assert_eq!(
        body["messages"],
        json!([
            {"role": "system", "content": "Answer like a pirate."},
            {"role": "user", "content": "/help me"},
        ])
    );
    assert_eq!(reply["request"]["mode"], "chat");

    // Collections chosen for that chat in the window are not searched for a quick ask.
    svc.knowledge_set(&id, &["0123456789abcdef01234567".to_owned()])
        .unwrap();
    let (_, reply) = ask(&svc, "Another", DAY, None).unwrap();
    assert!(reply["request"].get("knowledge").is_none_or(Value::is_null));
    // The effort waiting for the next chat in the window still waits.
    let settings = svc.settings.get().unwrap();
    assert!(
        settings
            .get(crate::dev::effort::CHATS_KEY)
            .and_then(JsonValue::as_object)
            .is_some_and(|m| m.get("next").is_some())
    );
}

#[test]
fn a_model_on_another_computer_is_neither_offered_nor_used() {
    both_kinds(a_model_on_another_computer_is_neither_offered_nor_used_for);
}

fn a_model_on_another_computer_is_neither_offered_nor_used_for(kind: Kind) {
    let local = server("Here");
    let remote = server("There");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (_, model) = connect_elsewhere(kind, &svc.settings, &remote);
    svc.settings
        .update(|s| s.set("model", model.as_str()))
        .unwrap();
    let before = remote.requests.lock().unwrap().len();
    let offered = svc.quick_models().unwrap();
    assert_eq!(
        remote.requests.lock().unwrap().len(),
        before,
        "not even asked"
    );
    let names: Vec<&str> = offered["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    // The embedding model can't chat; the remote default gives way to the first one here.
    assert_eq!(names, ["gemma3:4b", MODEL]);
    assert_eq!(offered["model"], "gemma3:4b");

    let (sink, _rx) = channel();
    let error = svc.quick_ask("Hello", &model, DAY, None, sink).unwrap_err();
    assert_eq!(error, quick::REMOTE);
    assert_eq!(
        remote.requests.lock().unwrap().len(),
        before,
        "refused without asking that computer anything"
    );
    assert!(svc.list(None).unwrap().is_empty(), "nothing was saved");
}

#[test]
fn two_questions_at_the_same_moment_share_the_days_chat() {
    let fake = server("An answer");
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let gate = std::sync::Barrier::new(2);
    let results: Vec<_> = std::thread::scope(|scope| {
        let ask = |text: &'static str| {
            let (svc, gate) = (&svc, &gate);
            scope.spawn(move || {
                let (sink, _rx) = channel();
                gate.wait();
                svc.quick_ask(text, MODEL, DAY, None, sink)
            })
        };
        [ask("One"), ask("Two")]
            .into_iter()
            .collect::<Vec<_>>()
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect()
    });
    idle(&svc);
    assert_eq!(svc.list(None).unwrap().len(), 1, "one chat for the day");
    // The second is saved in that chat, or told to wait when the first is still being answered.
    let asked = results.iter().filter(|r| r.is_ok()).count();
    assert!(asked >= 1);
    for refused in results.iter().filter_map(|r| r.as_ref().err()) {
        assert_eq!(refused, quick::STILL_ANSWERING);
    }
    let id = svc.list(None).unwrap()[0].id.clone();
    let chat = svc.store.get(&id).unwrap().unwrap();
    let questions = chat.messages().iter().filter(|m| m.role() == "user");
    assert_eq!(questions.count(), asked);
}

#[test]
fn the_box_opens_and_stops_only_quick_asks_chats() {
    let fake = server("Hi");
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let (sink, rx) = channel();
    let start = svc.send(None, "An ordinary chat", MODEL, sink).unwrap();
    until_saved(&rx);
    idle(&svc);
    let ordinary = start["chat"]["id"].as_str().unwrap();
    assert_eq!(svc.quick_chat(ordinary).unwrap_err(), quick::GONE);
    let (id, _) = ask(&svc, "A quick one", DAY, None).unwrap();
    assert_eq!(svc.quick_chat(&id), Ok(()));
}

#[test]
fn the_default_chat_model_is_chosen_first() {
    let fake = server("Hi");
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    svc.settings.update(|s| s.set("model", MODEL)).unwrap();
    assert_eq!(svc.quick_models().unwrap()["model"], MODEL);
}

#[test]
fn a_question_waits_while_a_game_runs_and_can_be_stopped() {
    let fake = server("Later");
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    svc.game.set_test_status(crate::game_mode::Status::Unloaded);
    let (sink, rx) = channel();
    let start = svc
        .quick_ask("During a game", MODEL, DAY, None, sink)
        .unwrap();
    let id = start["chat"]["id"].as_str().unwrap();
    loop {
        let event = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        if event["type"] == "game_pause" {
            assert_eq!(event["paused"], true);
            break;
        }
    }
    assert!(fake.chat_bodies().is_empty(), "no model is loaded");
    assert_eq!(
        svc.get(id).unwrap()["chat"]["messages"][0]["content"],
        "During a game",
        "the question is saved"
    );
    let (sink, _rx) = channel();
    assert_eq!(
        svc.quick_ask("Another", MODEL, DAY, None, sink)
            .unwrap_err(),
        quick::STILL_ANSWERING
    );
    assert_eq!(svc.stop_all(Duration::from_secs(5)), (1, 0));
    assert!(fake.chat_bodies().is_empty());
}

#[test]
fn bad_dates_chats_and_an_empty_question_save_nothing() {
    let fake = server("Hi");
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    for day in [
        "",
        "2026-2-1",
        "2026-13-01",
        "2026-02-29",
        "2026-00-10",
        "2026-01-32",
        "24/12/2026",
        "2026-12-2é",
    ] {
        assert_eq!(ask(&svc, "Hi", day, None).unwrap_err(), "Invalid date");
    }
    assert!(ask(&svc, "Hi", "2028-02-29", None).is_ok());
    assert!(ask(&svc, "  ", DAY, None).is_err());
    assert_eq!(
        ask(&svc, "Hi", DAY, Some("../etc/passwd")).unwrap_err(),
        "Invalid chat id"
    );
    // An ordinary chat can't be named as the one a follow-up belongs to.
    let (sink, rx) = channel();
    let start = svc.send(None, "An ordinary chat", MODEL, sink).unwrap();
    until_saved(&rx);
    let error = ask(&svc, "Hi", DAY, start["chat"]["id"].as_str()).unwrap_err();
    assert_eq!(error, quick::GONE);
    assert_eq!(svc.list(None).unwrap().len(), 2);
}

/// Quit ends a quick ask as any exit does: the running reply is stopped and saved. Until then the
/// box can stop it, and only in a Quick asks chat.
#[test]
fn stop_and_quit_end_a_running_quick_ask() {
    let fake = server("Later");
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let (sink, rx) = channel();
    let ordinary = svc.send(None, "An ordinary chat", MODEL, sink).unwrap();
    until_saved(&rx);
    idle(&svc);
    let ordinary = ordinary["chat"]["id"].as_str().unwrap();
    assert_eq!(svc.quick_stop(ordinary).unwrap_err(), quick::GONE);
    assert_eq!(svc.quick_stop("../x").unwrap_err(), "Invalid chat id");

    // Waiting for a game is a running reply like any other.
    svc.game.set_test_status(crate::game_mode::Status::Unloaded);
    let start = |text| {
        let (sink, rx) = channel();
        let start = svc.quick_ask(text, MODEL, DAY, None, sink).unwrap();
        (start["chat"]["id"].as_str().unwrap().to_owned(), rx)
    };
    let (id, _rx) = start("Stopped in the box");
    assert!(svc.quick_stop(&id).unwrap());
    idle(&svc);
    assert!(!svc.quick_stop(&id).unwrap(), "nothing is running");

    let (_, _rx) = start("Running at Quit");
    let report = crate::lifecycle::shutdown::run(Some(&svc), None, None, None);
    assert_eq!((report.replies_stopped, report.replies_unsaved), (1, 0));
    assert!(!svc.any_busy());
}
