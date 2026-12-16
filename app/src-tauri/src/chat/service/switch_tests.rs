//! Review step 1: moving an existing chat to another computer, with fake Ollama servers for
//! this PC and for the other computers.

use super::*;
use crate::test_support::{FakeOllama, TempDir, json_reply, show_reply, stream_lines};
use observatory_ollama::RetryPolicy;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

const SECRET: &str = "LOCAL-ONLY C:/work/secret.txt says 4217";

/// A server that knows `qwen3:8b` and answers every chat with `reply`.
fn server(reply: &'static str) -> FakeOllama {
    FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/tags" => json_reply(s, 200, &json!({"models": [{"name": "qwen3:8b"}]})),
        "/api/show" => json_reply(s, 200, &show_reply(false)),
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

/// Points "Ollama on another computer" at `fake` (a home-network address: no dialog) and
/// returns its origin and the model id the picker would send.
fn use_remote(svc: &ChatService, fake: &FakeOllama) -> (String, String) {
    let origin = format!("http://{}", fake.addr);
    let settings = crate::remote_ollama::save(&svc.settings, &json!({"address": origin}), |_| {
        unreachable!("a home-network address needs no dialog")
    })
    .unwrap();
    let config = crate::remote_ollama::Config::read(&settings).unwrap();
    let models = crate::remote_ollama::remote_catalog(&svc.settings, &config).unwrap();
    (origin, models[0].id.clone())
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

fn send(
    svc: &Arc<ChatService>,
    chat: Option<&str>,
    text: &str,
    model: &str,
) -> Result<(String, Value), String> {
    let (tx, rx) = mpsc::channel();
    let start = svc.send(
        chat,
        text,
        model,
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
    )?;
    let id = start["chat"]["id"].as_str().unwrap().to_owned();
    Ok((id, until_saved(&rx)))
}

/// The message id the refusal asks about.
fn through(error: &str) -> String {
    let (_, tail) = error.rsplit_once("(historyChoice ").expect(error);
    tail.trim_end_matches(')').to_owned()
}

fn chats(fake: &FakeOllama) -> Vec<Value> {
    fake.chat_bodies()
}

#[test]
fn an_existing_chat_moved_to_another_computer_sends_no_history_without_a_choice() {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "Read my secret file", "qwen3:8b").unwrap();
    let local_reply = svc.store.get(&id).unwrap().unwrap().messages()[1]
        .id()
        .to_owned();

    // This PC → another computer: refused before anything is saved or sent.
    let (origin, model) = use_remote(&svc, &remote);
    let error = send(&svc, Some(&id), "Hello there", &model).unwrap_err();
    assert!(error.contains("another computer"), "{error}");
    assert!(error.contains(&origin), "{error}");
    assert_eq!(through(&error), local_reply);
    assert!(
        chats(&remote).is_empty(),
        "nothing reaches the new computer"
    );
    assert_eq!(svc.store.get(&id).unwrap().unwrap().messages().len(), 2);
    // A choice must name a message that belongs to another machine and the right computer.
    assert!(
        svc.choose_history(&id, &model, "maybe", &local_reply)
            .is_err()
    );
    assert!(
        svc.choose_history(&id, "qwen3:8b", "fresh", &local_reply)
            .is_err()
    );
    assert_eq!(svc.store.get(&id).unwrap().unwrap().get(switch::KEY), None);
    // A message that is not in the chat is refused.
    assert!(
        svc.choose_history(&id, &model, "fresh", "0123456789abcdef")
            .is_err()
    );

    // Start fresh: only the new message goes, and "What was sent" says what was left out.
    svc.choose_history(&id, &model, "fresh", &local_reply)
        .unwrap();
    let before = chats(&remote).len();
    let (_, reply) = send(&svc, Some(&id), "Hello there", &model).unwrap();
    let body = &chats(&remote)[before];
    let text = body["messages"].to_string();
    assert!(!text.contains("4217") && !text.contains("secret"), "{text}");
    assert!(text.contains("Hello there"));
    assert_eq!(reply["request"]["historyChoice"]["choice"], "fresh");
    assert_eq!(reply["request"]["historyChoice"]["withheld"], 2);
    assert_eq!(reply["request"]["historyChoice"]["origin"], origin);
    let rebuilt = svc
        .request_body(&id, reply["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(rebuilt["exact"], true, "{rebuilt}");
    assert!(!rebuilt["rounds"].to_string().contains("4217"));
    let listed = rebuilt["messages"].as_array().unwrap();
    assert!(
        listed[1]["skipped"]
            .as_str()
            .unwrap()
            .contains("another computer"),
        "{rebuilt}"
    );

    // The choice holds for later replies on that computer.
    let before = chats(&remote).len();
    let (_, reply) = send(&svc, Some(&id), "And again", &model).unwrap();
    let text = chats(&remote)[before]["messages"].to_string();
    assert!(text.contains("remote answer") && !text.contains("4217"));
    assert_eq!(reply["request"]["historyChoice"]["withheld"], 2);

    // Back to this PC: no choice needed, and this PC gets everything.
    let local_before = chats(&local).len();
    send(&svc, Some(&id), "Local again", "qwen3:8b").unwrap();
    assert!(
        chats(&local)[local_before]
            .to_string()
            .contains("remote answer")
    );

    // New messages from this PC: the other computer asks again, and Include sends them.
    let error = send(&svc, Some(&id), "Remote again", &model).unwrap_err();
    let newest = through(&error);
    assert_ne!(newest, local_reply);
    let before = chats(&remote).len();
    svc.choose_history(&id, &model, "include", &newest).unwrap();
    let (_, reply) = send(&svc, Some(&id), "Remote again", &model).unwrap();
    assert!(chats(&remote)[before].to_string().contains("4217"));
    assert_eq!(reply["request"]["historyChoice"]["choice"], "include");
    assert_eq!(reply["request"]["historyChoice"]["withheld"], 0);
}

#[test]
fn moving_between_two_other_computers_asks_again() {
    let local = server("unused");
    let first = server("FIRST-MACHINE result");
    let second = server("second answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (_, model) = use_remote(&svc, &first);
    let (id, _) = send(&svc, None, "Start on the first computer", &model).unwrap();
    // Same computer: no choice needed.
    send(&svc, Some(&id), "Still the first", &model).unwrap();

    let (_, model) = use_remote(&svc, &second);
    let error = send(&svc, Some(&id), "Now the second", &model).unwrap_err();
    assert!(chats(&second).is_empty());
    svc.choose_history(&id, &model, "fresh", &through(&error))
        .unwrap();
    send(&svc, Some(&id), "Now the second", &model).unwrap();
    let text = chats(&second)[0]["messages"].to_string();
    assert!(!text.contains("FIRST-MACHINE"), "{text}");
    assert!(local.chat_bodies().is_empty());
}

#[test]
fn regenerating_a_reply_from_this_pc_on_another_computer_resends_only_the_question() {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "First", "qwen3:8b").unwrap();
    send(&svc, Some(&id), "Second", "qwen3:8b").unwrap();
    let (_, model) = use_remote(&svc, &remote);
    // The question before the replaced reply is fine; the reply before it is not.
    let error = svc.regenerate(&id, &model, Box::new(|_| {})).unwrap_err();
    let first_reply = svc.store.get(&id).unwrap().unwrap().messages()[1]
        .id()
        .to_owned();
    assert_eq!(through(&error), first_reply);
    assert!(chats(&remote).is_empty());
    svc.choose_history(&id, &model, "fresh", &first_reply)
        .unwrap();
    let (tx, rx) = mpsc::channel();
    svc.regenerate(
        &id,
        &model,
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
    )
    .unwrap();
    let reply = until_saved(&rx);
    let text = chats(&remote)[0]["messages"].to_string();
    assert!(text.contains("Second") && !text.contains("4217"), "{text}");
    assert_eq!(reply["request"]["historyChoice"]["withheld"], 2);
}

#[test]
fn editing_a_later_message_on_another_computer_needs_the_choice_too() {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "First", "qwen3:8b").unwrap();
    send(&svc, Some(&id), "Second", "qwen3:8b").unwrap();
    let (_, model) = use_remote(&svc, &remote);
    let chat = svc.store.get(&id).unwrap().unwrap();
    let (second, first_reply) = (
        chat.messages()[2].id().to_owned(),
        chat.messages()[1].id().to_owned(),
    );
    let error = svc
        .edit(&id, &second, "Second, edited", &model, Box::new(|_| {}))
        .unwrap_err();
    assert_eq!(through(&error), first_reply);
    assert_eq!(svc.store.get(&id).unwrap().unwrap().messages().len(), 4);
    assert!(chats(&remote).is_empty());
    svc.choose_history(&id, &model, "fresh", &first_reply)
        .unwrap();
    let (tx, rx) = mpsc::channel();
    svc.edit(
        &id,
        &second,
        "Second, edited",
        &model,
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
    )
    .unwrap();
    until_saved(&rx);
    let text = chats(&remote)[0]["messages"].to_string();
    assert!(
        text.contains("Second, edited") && !text.contains("4217"),
        "{text}"
    );
    assert!(!text.contains("First"), "{text}");
}
