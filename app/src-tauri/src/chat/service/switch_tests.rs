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

/// Side Chat on `svc`'s data, sending to Settings' default model.
fn side(svc: &ChatService, dir: &TempDir) -> Arc<crate::side_chat::service::SideChatService> {
    Arc::new(
        crate::side_chat::service::SideChatService::new(
            &dir.0,
            Arc::clone(&svc.settings),
            svc.client.clone(),
            svc.config.clone(),
        )
        .unwrap(),
    )
}

/// One side question with "Can see main chat" on `main`: the `start` event.
fn side_ask(side: &Arc<crate::side_chat::service::SideChatService>, main: &str) -> Value {
    let (tx, rx) = mpsc::channel();
    let shown = side.destination().unwrap();
    let shown: Value = serde_json::to_value(&shown).unwrap();
    let shown = serde_json::from_value(shown["destination"].clone()).unwrap();
    let question = json!([{ "role": "user", "content": "Side question" }]);
    let start = side
        .send(
            &question,
            Some(main),
            &shown,
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .unwrap();
    loop {
        let event = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        if event["type"] == "done" {
            return start;
        }
    }
}

/// Review follow-up 1: Side Chat's copy of the main chat obeys the chat's history choice for
/// Side Chat's computer. With no choice, earlier messages for another machine stay out and the
/// panel is told which message to ask about.
#[test]
fn side_chat_sends_only_the_main_chat_messages_its_computer_may_have() {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "Read my secret file", "qwen3:8b").unwrap();
    let local_reply = svc.store.get(&id).unwrap().unwrap().messages()[1]
        .id()
        .to_owned();
    let (_, model) = use_remote(&svc, &remote);
    svc.settings
        .update(|s| s.set("model", model.clone()))
        .unwrap();
    let side = side(&svc, &dir);

    // No choice yet: nothing from this PC's turn goes, and the panel can ask.
    let start = side_ask(&side, &id);
    let text = chats(&remote).last().unwrap()["messages"].to_string();
    assert!(!text.contains("4217") && !text.contains("secret"), "{text}");
    assert!(text.contains("Side question"));
    assert_eq!(start["sawMainChat"]["leftOut"], 2, "{start}");
    assert_eq!(start["sawMainChat"]["choose"], local_reply.as_str());
    assert_eq!(start["sawMainChat"]["included"], 0);

    // Start fresh: still left out, nothing to choose.
    svc.choose_history(&id, &model, "fresh", &local_reply)
        .unwrap();
    let start = side_ask(&side, &id);
    let text = chats(&remote).last().unwrap()["messages"].to_string();
    assert!(!text.contains("4217"), "{text}");
    assert_eq!(start["sawMainChat"]["leftOut"], 2);
    assert!(start["sawMainChat"]["choose"].is_null());

    // Include: the copy goes, as chosen.
    svc.choose_history(&id, &model, "include", &local_reply)
        .unwrap();
    let start = side_ask(&side, &id);
    let text = chats(&remote).last().unwrap()["messages"].to_string();
    assert!(text.contains("4217"), "{text}");
    assert_eq!(start["sawMainChat"]["leftOut"], 0);
    assert_eq!(start["sawMainChat"]["included"], 2);

    // Side Chat on this PC needs no choice.
    let local_side_before = chats(&local).len();
    svc.settings.update(|s| s.set("model", "qwen3:8b")).unwrap();
    let start = side_ask(&side, &id);
    assert_eq!(start["sawMainChat"]["leftOut"], 0);
    assert!(
        chats(&local)[local_side_before]
            .to_string()
            .contains("4217")
    );
}

/// Review follow-up 2: turning the connection off forgets the chat's choice for that address,
/// so an address reassigned on the home network does not inherit "include".
#[test]
fn turning_the_connection_off_forgets_history_choices_for_that_address() {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "Read my secret file", "qwen3:8b").unwrap();
    let (_, model) = use_remote(&svc, &remote);
    let error = send(&svc, Some(&id), "Hello", &model).unwrap_err();
    svc.choose_history(&id, &model, "include", &through(&error))
        .unwrap();
    send(&svc, Some(&id), "Hello", &model).unwrap();

    // Off, then the same address on again: a new connection asks again.
    crate::remote_ollama::save(&svc.settings, &Value::Null, |_| unreachable!()).unwrap();
    let (_, model) = use_remote(&svc, &remote);
    let before = chats(&remote).len();
    let error = send(&svc, Some(&id), "Hello again", &model).unwrap_err();
    assert!(error.contains("historyChoice"), "{error}");
    assert_eq!(chats(&remote).len(), before, "nothing was sent");
}

/// Review follow-up 3: "Summarise older messages…" with a model on another computer obeys the
/// same choice: it asks first, a fresh start keeps earlier messages out, include sends them.
#[test]
fn summarising_with_another_computer_obeys_the_history_choice() {
    let local = server(SECRET);
    let remote = server("A short summary.");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "Read my secret file", "qwen3:8b").unwrap();
    let (_, model) = use_remote(&svc, &remote);
    let chat = svc.store.get(&id).unwrap().unwrap();
    let (first, last) = (
        chat.messages()[0].id().to_owned(),
        chat.messages()[1].id().to_owned(),
    );

    let error = svc.summarise(&id, &first, &last, &model).unwrap_err();
    assert_eq!(through(&error), last);
    assert!(chats(&remote).is_empty());

    svc.choose_history(&id, &model, "fresh", &last).unwrap();
    let error = svc.summarise(&id, &first, &last, &model).unwrap_err();
    assert!(error.contains("start fresh"), "{error}");
    assert!(chats(&remote).is_empty());

    svc.choose_history(&id, &model, "include", &last).unwrap();
    let written = svc.summarise(&id, &first, &last, &model).unwrap();
    assert_eq!(written["text"], "A short summary.");
    assert!(chats(&remote)[0]["messages"].to_string().contains("4217"));
}

/// Review follow-up 8: a summary that reaches back before the switch is dropped with the
/// messages it was written from, and the cut grows to its end. Later summaries stay.
#[test]
fn withhold_drops_a_summary_that_reaches_back_before_the_switch() {
    use crate::chat::context::{Active, Summary};
    let message = |n: usize| observatory_ollama::HistoryMessage {
        role: if n.is_multiple_of(2) {
            "user"
        } else {
            "assistant"
        }
        .to_owned(),
        content: format!("message {n}"),
        images: Vec::new(),
    };
    let summary = |first: usize, last: usize| Active {
        summary: Summary {
            compaction: None,
            id: format!("s{first}"),
            ids: Vec::new(),
            text: format!("summary {first}-{last}"),
            model: "m".into(),
            created_at: String::new(),
        },
        first,
        last,
    };
    let mut history: Vec<_> = (0..8).map(message).collect();
    let mut active = vec![summary(1, 3), summary(6, 7)];
    // The switch is after message 1, but the first summary covers up to message 3.
    let withheld = switch::withhold(&mut history, &mut active, 2);
    assert_eq!(withheld, 4);
    assert_eq!(active.len(), 1);
    assert_eq!((active[0].first, active[0].last), (6, 7));
    for m in &history[..4] {
        assert_eq!(m.role, switch::WITHHELD);
        assert!(m.content.is_empty());
    }
    assert_eq!(history[4].content, "message 4");
}
