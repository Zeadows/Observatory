//! Review step 1: moving an existing chat to another computer, with fake Ollama servers for
//! this PC and for the other computers.

use super::*;
use crate::remote_ollama::Kind;
use crate::test_support::{
    FakeOllama, TempDir, both_kinds, connect_elsewhere, disconnect, json_reply, show_reply,
    stream_lines,
};
use observatory_ollama::RetryPolicy;
use std::sync::Mutex;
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

/// Connects `fake` as another computer and returns its origin and the model id the picker
/// would send.
fn use_remote(kind: Kind, svc: &ChatService, fake: &FakeOllama) -> (String, String) {
    connect_elsewhere(kind, &svc.settings, fake)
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
    mark(error, "(historyChoice ").0
}

/// A refusal's mark: the message id and the connection id after it. The first mark, as the page
/// reads it: the words before it hold no names, and a file name in the list after it may.
fn mark(error: &str, start: &str) -> (String, Option<String>) {
    let (_, tail) = error.split_once(start).expect(error);
    let mut words = tail.trim_end_matches(')').split(' ');
    let id = words.next().unwrap_or_default().to_owned();
    let address = words.next().filter(|w| !w.starts_with('['));
    (id, address.map(str::to_owned))
}

/// The connection id of the other computer behind `model` now.
fn address(svc: &ChatService, model: &str) -> Option<String> {
    let settings = svc.settings.get().unwrap();
    crate::remote_ollama::Destination::from_id(&svc.settings, &settings, &svc.client, model)
        .unwrap()
        .address_id
}

fn chats(fake: &FakeOllama) -> Vec<Value> {
    fake.chat_bodies()
}

#[test]
fn an_existing_chat_moved_to_another_computer_sends_no_history_without_a_choice() {
    both_kinds(an_existing_chat_moved_to_another_computer_sends_no_history_without_a_choice_for);
}

fn an_existing_chat_moved_to_another_computer_sends_no_history_without_a_choice_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "Read my secret file", "qwen3:8b").unwrap();
    let local_reply = svc.store.get(&id).unwrap().unwrap().messages()[1]
        .id()
        .to_owned();

    // This PC → another computer: refused before anything is saved or sent.
    let (origin, model) = use_remote(kind, &svc, &remote);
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
    both_kinds(moving_between_two_other_computers_asks_again_for);
}

fn moving_between_two_other_computers_asks_again_for(kind: Kind) {
    let local = server("unused");
    let first = server("FIRST-MACHINE result");
    let second = server("second answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (_, model) = use_remote(kind, &svc, &first);
    let (id, _) = send(&svc, None, "Start on the first computer", &model).unwrap();
    // Same computer: no choice needed.
    send(&svc, Some(&id), "Still the first", &model).unwrap();

    let (_, model) = use_remote(kind, &svc, &second);
    let error = send(&svc, Some(&id), "Now the second", &model).unwrap_err();
    assert!(chats(&second).is_empty());
    svc.choose_history(&id, &model, "fresh", &through(&error))
        .unwrap();
    send(&svc, Some(&id), "Now the second", &model).unwrap();
    let text = chats(&second)[0]["messages"].to_string();
    assert!(!text.contains("FIRST-MACHINE"), "{text}");
    assert!(local.chat_bodies().is_empty());
}

/// H6: Regenerate on another computer sends the question again, so it goes through the
/// history choice like any earlier message, and "Start fresh" never replays it.
#[test]
fn regenerating_on_another_computer_asks_and_start_fresh_never_replays_the_question() {
    both_kinds(
        regenerating_on_another_computer_asks_and_start_fresh_never_replays_the_question_for,
    );
}

fn regenerating_on_another_computer_asks_and_start_fresh_never_replays_the_question_for(
    kind: Kind,
) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "First", "qwen3:8b").unwrap();
    send(&svc, Some(&id), "Second LOCAL-QUESTION", "qwen3:8b").unwrap();
    let (_, model) = use_remote(kind, &svc, &remote);
    let second = svc.store.get(&id).unwrap().unwrap().messages()[2]
        .id()
        .to_owned();
    // The question being answered again belongs to this PC: asked about first.
    let error = svc.regenerate(&id, &model, Box::new(|_| {})).unwrap_err();
    assert_eq!(through(&error), second);
    assert!(chats(&remote).is_empty());
    // Start fresh leaves that question out too, so there is nothing to answer.
    svc.choose_history(&id, &model, "fresh", &second).unwrap();
    let error = svc.regenerate(&id, &model, Box::new(|_| {})).unwrap_err();
    assert!(error.contains("start fresh"), "{error}");
    assert!(chats(&remote).is_empty(), "nothing replayed");
    assert_eq!(svc.store.get(&id).unwrap().unwrap().messages().len(), 4);
    // Include: sent as chosen.
    svc.choose_history(&id, &model, "include", &second).unwrap();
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
    assert!(
        text.contains("LOCAL-QUESTION") && text.contains("4217"),
        "{text}"
    );
    assert_eq!(reply["request"]["historyChoice"]["choice"], "include");
}

#[test]
fn editing_a_later_message_on_another_computer_needs_the_choice_too() {
    both_kinds(editing_a_later_message_on_another_computer_needs_the_choice_too_for);
}

fn editing_a_later_message_on_another_computer_needs_the_choice_too_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "First", "qwen3:8b").unwrap();
    send(&svc, Some(&id), "Second", "qwen3:8b").unwrap();
    let (_, model) = use_remote(kind, &svc, &remote);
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
    both_kinds(side_chat_sends_only_the_main_chat_messages_its_computer_may_have_for);
}

fn side_chat_sends_only_the_main_chat_messages_its_computer_may_have_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "Read my secret file", "qwen3:8b").unwrap();
    let local_reply = svc.store.get(&id).unwrap().unwrap().messages()[1]
        .id()
        .to_owned();
    let (_, model) = use_remote(kind, &svc, &remote);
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
    both_kinds(turning_the_connection_off_forgets_history_choices_for_that_address_for);
}

fn turning_the_connection_off_forgets_history_choices_for_that_address_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "Read my secret file", "qwen3:8b").unwrap();
    let (_, model) = use_remote(kind, &svc, &remote);
    let error = send(&svc, Some(&id), "Hello", &model).unwrap_err();
    svc.choose_history(&id, &model, "include", &through(&error))
        .unwrap();
    send(&svc, Some(&id), "Hello", &model).unwrap();

    // Off, then the same address on again: a new connection asks again.
    disconnect(kind, &svc.settings);
    let (_, model) = use_remote(kind, &svc, &remote);
    let before = chats(&remote).len();
    let error = send(&svc, Some(&id), "Hello again", &model).unwrap_err();
    assert!(error.contains("historyChoice"), "{error}");
    assert_eq!(chats(&remote).len(), before, "nothing was sent");
}

/// Review follow-up 3: "Summarise older messages…" with a model on another computer obeys the
/// same choice: it asks first, a fresh start keeps earlier messages out, include sends them.
#[test]
fn summarising_with_another_computer_obeys_the_history_choice() {
    both_kinds(summarising_with_another_computer_obeys_the_history_choice_for);
}

fn summarising_with_another_computer_obeys_the_history_choice_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("A short summary.");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "Read my secret file", "qwen3:8b").unwrap();
    let (_, model) = use_remote(kind, &svc, &remote);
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
    let withheld = switch::withhold(&mut history, &mut active, 2, switch::WITHHELD);
    assert_eq!(withheld, 4);
    assert_eq!(active.len(), 1);
    assert_eq!((active[0].first, active[0].last), (6, 7));
    for m in &history[..4] {
        assert_eq!(m.role, switch::WITHHELD);
        assert!(m.content.is_empty());
    }
    assert_eq!(history[4].content, "message 4");
}

/// A server whose first chat waits until `gate` is released (a local answer still streaming).
fn held_server(reply: &'static str, gate: Arc<(Mutex<bool>, std::sync::Condvar)>) -> FakeOllama {
    FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/tags" => json_reply(s, 200, &json!({"models": [{"name": "qwen3:8b"}]})),
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/chat" => {
            let (open, wake) = &*gate;
            let mut open = open.lock().unwrap();
            while !*open {
                open = wake.wait(open).unwrap();
            }
            drop(open);
            stream_lines(
                s,
                &[json!({"message": {"role": "assistant", "content": reply}})],
            );
        }
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

/// A text file saved as an upload, ready to attach.
fn text_upload(svc: &ChatService, name: &str, text: &str) -> String {
    svc.uploads()
        .save(observatory_chats::NewUpload {
            name: name.to_owned(),
            bytes: text.as_bytes().to_vec(),
            format: Some(observatory_chats::Format::Text),
            text: text.to_owned(),
            ..observatory_chats::NewUpload::default()
        })
        .unwrap()
        .id()
        .to_owned()
}

fn send_files(
    svc: &Arc<ChatService>,
    chat: Option<&str>,
    text: &str,
    model: &str,
    files: &[String],
) -> (String, Value) {
    let (tx, rx) = mpsc::channel();
    let start = svc
        .send_with_files(
            chat,
            text,
            model,
            files,
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .unwrap();
    let id = start["chat"]["id"].as_str().unwrap().to_owned();
    (id, until_saved(&rx))
}

/// The files mark's message id.
fn files_for(error: &str) -> String {
    mark(error, "(resendFiles ").0
}

/// The file names the files mark lists (a JSON list after the ids).
fn files_listed(error: &str) -> Vec<String> {
    let (_, tail) = error.split_once("(resendFiles ").expect(error);
    let list = &tail[tail.find('[').expect(error)..tail.len() - 1];
    serde_json::from_str(list).expect(error)
}

/// H5: a question saved for this PC whose answer is still being written belongs to this PC,
/// so a remote Side Chat with "Can see main chat" leaves it out.
#[test]
fn a_remote_side_chat_leaves_out_a_local_question_whose_answer_is_still_streaming() {
    both_kinds(a_remote_side_chat_leaves_out_a_local_question_whose_answer_is_still_streaming_for);
}

fn a_remote_side_chat_leaves_out_a_local_question_whose_answer_is_still_streaming_for(kind: Kind) {
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let local = held_server(SECRET, Arc::clone(&gate));
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (tx, rx) = mpsc::channel();
    let start = svc
        .send(
            None,
            "LOCAL-ONLY question about C:/work/secret.txt",
            "qwen3:8b",
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .unwrap();
    let id = start["chat"]["id"].as_str().unwrap().to_owned();
    let question = svc.store.get(&id).unwrap().unwrap().messages()[0].clone();
    assert_eq!(question.role(), "user");
    assert!(
        question.get(switch::RECIPIENT).is_some(),
        "saved with its recipient"
    );

    let (_, model) = use_remote(kind, &svc, &remote);
    svc.settings
        .update(|s| s.set("model", model.clone()))
        .unwrap();
    let side = side(&svc, &dir);
    let start = side_ask(&side, &id);
    let text = chats(&remote).last().unwrap()["messages"].to_string();
    assert!(
        !text.contains("LOCAL-ONLY") && !text.contains("secret"),
        "{text}"
    );
    assert_eq!(start["sawMainChat"]["leftOut"], 1, "{start}");
    assert_eq!(start["sawMainChat"]["choose"], question.id());

    // Let the local answer finish.
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    until_saved(&rx);
}

/// H5: after an interrupted turn (the question saved, its reply never saved), an ordinary
/// Send to another computer asks first, and "Start fresh" keeps the question and its
/// expanded file out. A question saved before recipients were recorded counts as unknown.
#[test]
fn an_unanswered_question_and_its_file_stay_off_another_computer_after_a_reopen() {
    both_kinds(an_unanswered_question_and_its_file_stay_off_another_computer_after_a_reopen_for);
}

fn an_unanswered_question_and_its_file_stay_off_another_computer_after_a_reopen_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let file = text_upload(&svc, "plan.txt", "FILE-SECRET-9931");
    let (id, _) = send_files(&svc, None, "ORPHAN question", "qwen3:8b", &[file]);
    // The reply was never saved (the app closed, or its save failed).
    for legacy in [false, true] {
        svc.store
            .update(&id, |c| {
                if c.messages().last().is_some_and(|m| m.role() == "assistant") {
                    c.messages_mut().pop();
                }
                if legacy {
                    c.messages_mut()[0].remove(switch::RECIPIENT);
                }
                c.remove(switch::KEY);
                true
            })
            .unwrap();
        let (_, model) = use_remote(kind, &svc, &remote);
        let before = chats(&remote).len();
        let error = send(&svc, Some(&id), "Hello there", &model).unwrap_err();
        let orphan = svc.store.get(&id).unwrap().unwrap().messages()[0]
            .id()
            .to_owned();
        assert_eq!(through(&error), orphan, "legacy: {legacy}");
        assert_eq!(chats(&remote).len(), before, "nothing was sent");
        svc.choose_history(&id, &model, "fresh", &orphan).unwrap();
        send(&svc, Some(&id), "Hello there", &model).unwrap();
        let text = chats(&remote)[before]["messages"].to_string();
        assert!(text.contains("Hello there"));
        assert!(
            !text.contains("ORPHAN") && !text.contains("FILE-SECRET"),
            "legacy {legacy}: {text}"
        );
        // Back to a single unanswered question for the next round.
        svc.store
            .update(&id, |c| {
                c.messages_mut().truncate(1);
                true
            })
            .unwrap();
    }
}

/// H6: editing a question whose files were for this PC, on another computer, needs a choice
/// that names those files. Leaving them out sends only the new text; keeping them is explicit.
#[test]
fn editing_on_another_computer_names_the_files_before_sending_them_again() {
    both_kinds(editing_on_another_computer_names_the_files_before_sending_them_again_for);
}

fn editing_on_another_computer_names_the_files_before_sending_them_again_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let file = text_upload(&svc, "notes.txt", "FILE-SECRET-5150");
    let (id, _) = send_files(&svc, None, "Read this", "qwen3:8b", &[file]);
    let question = svc.store.get(&id).unwrap().unwrap().messages()[0]
        .id()
        .to_owned();
    let (_, model) = use_remote(kind, &svc, &remote);
    let edit = |resend: switch::Resend| {
        let (tx, rx) = mpsc::channel();
        svc.edit_resending(
            &id,
            &question,
            "Read this again",
            &model,
            &resend,
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .map(|_| until_saved(&rx))
    };
    let error = edit(switch::Resend::default()).unwrap_err();
    assert!(error.contains("notes.txt"), "{error}");
    assert_eq!(files_for(&error), question);
    assert!(chats(&remote).is_empty(), "nothing was sent");
    // An answer for another message does not count.
    let error = edit(switch::Resend {
        message_id: Some("0123456789abcdef".into()),
        keep: true,
        address: address(&svc, &model),
        files: Some(vec!["notes.txt".into()]),
    })
    .unwrap_err();
    assert!(error.contains("resendFiles"), "{error}");
    assert!(chats(&remote).is_empty());

    edit(switch::Resend {
        message_id: Some(question.clone()),
        keep: false,
        address: address(&svc, &model),
        files: Some(vec!["notes.txt".into()]),
    })
    .unwrap();
    let text = chats(&remote)[0]["messages"].to_string();
    assert!(
        text.contains("Read this again") && !text.contains("FILE-SECRET"),
        "{text}"
    );
    let chat = svc.store.get(&id).unwrap().unwrap();
    assert!(chat.messages()[0].attachments().is_empty());

    // Keeping them is an explicit answer for that message (a second chat, same steps).
    let file = text_upload(&svc, "notes.txt", "FILE-SECRET-6262");
    let (second, _) = send_files(&svc, None, "Read that", "qwen3:8b", &[file]);
    let question = svc.store.get(&second).unwrap().unwrap().messages()[0]
        .id()
        .to_owned();
    let (tx, rx) = mpsc::channel();
    svc.edit_resending(
        &second,
        &question,
        "Read that again",
        &model,
        &switch::Resend {
            message_id: Some(question.clone()),
            keep: true,
            address: address(&svc, &model),
            files: Some(vec!["notes.txt".into()]),
        },
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
    )
    .unwrap();
    until_saved(&rx);
    let text = chats(&remote).last().unwrap()["messages"].to_string();
    assert!(text.contains("FILE-SECRET-6262"), "{text}");
}

/// H6 follow-up: a file name holding a comma, quotes, brackets or great length stays one name in
/// the question (a JSON list, never words split on commas), and the answer covers exactly the
/// files the question named: an answer for other names asks again and sends nothing.
#[test]
fn the_files_question_keeps_each_name_whole_and_the_answer_binds_to_those_files() {
    both_kinds(the_files_question_keeps_each_name_whole_and_the_answer_binds_to_those_files_for);
}

fn the_files_question_keeps_each_name_whole_and_the_answer_binds_to_those_files_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let long = format!("{}.txt", "long name ".repeat(40));
    let names = [
        "a, b.txt".to_owned(),
        "say \"hi\" [v2] (resendFiles 0123456789abcdef).txt".to_owned(),
        long,
    ];
    let files: Vec<String> = names
        .iter()
        .enumerate()
        .map(|(i, name)| text_upload(&svc, name, &format!("FILE-SECRET-{i}")))
        .collect();
    let (id, _) = send_files(&svc, None, "Read these", "qwen3:8b", &files);
    let chat = svc.store.get(&id).unwrap().unwrap();
    let question = chat.messages()[0].id().to_owned();
    let stored: Vec<String> = chat.messages()[0]
        .attachments()
        .iter()
        .map(|f| {
            f.as_object()
                .and_then(|o| o.get("name"))
                .and_then(JsonValue::as_str)
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(stored.len(), 3);
    assert!(stored[0].contains(','), "{stored:?}");
    let (_, model) = use_remote(kind, &svc, &remote);
    svc.choose_history(&id, &model, "include", &question)
        .unwrap();
    let regenerate = |resend: &switch::Resend| {
        let (tx, rx) = mpsc::channel();
        svc.regenerate_resending(
            &id,
            &model,
            resend,
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .map(|_| until_saved(&rx))
    };
    let error = regenerate(&switch::Resend::default()).unwrap_err();
    assert_eq!(files_for(&error), question);
    assert_eq!(files_listed(&error), stored, "each name once, whole");
    // The words never list the names, so none can be read as two files.
    assert!(
        !error
            .split("(resendFiles ")
            .next()
            .unwrap()
            .contains("a, b"),
        "{error}"
    );

    // An answer naming other files (or none) is not an answer for these: it asks again.
    let answer = |files: Option<Vec<String>>| switch::Resend {
        message_id: Some(question.clone()),
        keep: true,
        address: address(&svc, &model),
        files,
    };
    let split: Vec<String> = vec![
        "a".into(),
        "b.txt".into(),
        stored[1].clone(),
        stored[2].clone(),
    ];
    for wrong in [None, Some(split), Some(stored[..2].to_vec())] {
        let error = regenerate(&answer(wrong)).unwrap_err();
        assert_eq!(files_listed(&error), stored);
    }
    assert!(chats(&remote).is_empty(), "nothing was sent");

    regenerate(&answer(Some(stored.clone()))).unwrap();
    let sent = chats(&remote)[0]["messages"].to_string();
    for i in 0..3 {
        assert!(sent.contains(&format!("FILE-SECRET-{i}")), "{sent}");
    }
}

/// H6: Regenerate on another computer, with the question's file: after the history choice,
/// the file needs its own answer, and the question can't go without it (edit instead).
#[test]
fn regenerating_on_another_computer_names_the_files_too() {
    both_kinds(regenerating_on_another_computer_names_the_files_too_for);
}

fn regenerating_on_another_computer_names_the_files_too_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let file = text_upload(&svc, "notes.txt", "FILE-SECRET-7781");
    let (id, _) = send_files(&svc, None, "Read this", "qwen3:8b", &[file]);
    let question = svc.store.get(&id).unwrap().unwrap().messages()[0]
        .id()
        .to_owned();
    let (_, model) = use_remote(kind, &svc, &remote);
    let error = svc.regenerate(&id, &model, Box::new(|_| {})).unwrap_err();
    assert_eq!(through(&error), question, "a single exchange still asks");
    svc.choose_history(&id, &model, "include", &question)
        .unwrap();
    let error = svc.regenerate(&id, &model, Box::new(|_| {})).unwrap_err();
    assert_eq!(files_for(&error), question);
    let leave_out = switch::Resend {
        message_id: Some(question.clone()),
        keep: false,
        address: address(&svc, &model),
        files: Some(vec!["notes.txt".into()]),
    };
    let error = svc
        .regenerate_resending(&id, &model, &leave_out, Box::new(|_| {}))
        .unwrap_err();
    assert!(error.contains("edit it instead"), "{error}");
    assert!(chats(&remote).is_empty(), "nothing was sent");
    assert_eq!(svc.store.get(&id).unwrap().unwrap().messages().len(), 2);

    let (tx, rx) = mpsc::channel();
    svc.regenerate_resending(
        &id,
        &model,
        &switch::Resend {
            message_id: Some(question),
            keep: true,
            address: address(&svc, &model),
            files: Some(vec!["notes.txt".into()]),
        },
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
    )
    .unwrap();
    until_saved(&rx);
    assert!(
        chats(&remote)[0]["messages"]
            .to_string()
            .contains("FILE-SECRET-7781")
    );
}

/// H7: a chat that only ever used another computer counts as another machine's after the
/// connection is turned off and on again (the same address may now be another computer).
#[test]
fn a_reconnected_address_counts_as_another_machine_for_a_remote_only_chat() {
    both_kinds(a_reconnected_address_counts_as_another_machine_for_a_remote_only_chat_for);
}

fn a_reconnected_address_counts_as_another_machine_for_a_remote_only_chat_for(kind: Kind) {
    let local = server("unused");
    let remote = server("REMOTE-A private result");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (_, model) = use_remote(kind, &svc, &remote);
    let (id, reply) = send(&svc, None, "On the first connection", &model).unwrap();
    assert!(
        reply["request"]["destinationAddress"].is_string(),
        "{reply}"
    );
    send(&svc, Some(&id), "Same connection: no choice", &model).unwrap();

    disconnect(kind, &svc.settings);
    let (_, model) = use_remote(kind, &svc, &remote);
    let before = chats(&remote).len();
    let error = send(&svc, Some(&id), "After reconnecting", &model).unwrap_err();
    assert!(error.contains("historyChoice"), "{error}");
    assert_eq!(chats(&remote).len(), before, "nothing was sent");
    svc.choose_history(&id, &model, "fresh", &through(&error))
        .unwrap();
    send(&svc, Some(&id), "After reconnecting", &model).unwrap();
    let text = chats(&remote)[before]["messages"].to_string();
    assert!(
        !text.contains("REMOTE-A") && !text.contains("first connection"),
        "{text}"
    );
    assert!(local.chat_bodies().is_empty());
}

/// H8: a summary is bound to the computer the dialog named. If the model now resolves
/// elsewhere (the dialog said this PC), nothing is sent to either machine.
#[test]
fn a_summary_named_for_this_pc_is_never_sent_to_another_computer() {
    both_kinds(a_summary_named_for_this_pc_is_never_sent_to_another_computer_for);
}

fn a_summary_named_for_this_pc_is_never_sent_to_another_computer_for(kind: Kind) {
    let local = server("local summary");
    let remote = server("A short summary.");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (origin, model) = use_remote(kind, &svc, &remote);
    let (id, _) = send(&svc, None, "Something to summarise", &model).unwrap();
    let chat = svc.store.get(&id).unwrap().unwrap();
    let (first, last) = (
        chat.messages()[0].id().to_owned(),
        chat.messages()[1].id().to_owned(),
    );
    let before = chats(&remote).len();
    let error = svc
        .summarise_to(&id, &first, &last, &model, "local")
        .unwrap_err();
    assert!(error.contains("changed"), "{error}");
    let error = svc
        .summarise_to(&id, &first, &last, &model, "http://192.168.9.9:11434")
        .unwrap_err();
    assert!(error.contains("changed"), "{error}");
    assert_eq!(chats(&remote).len(), before);
    assert!(local.chat_bodies().is_empty());
    let written = svc
        .summarise_to(&id, &first, &last, &model, &origin)
        .unwrap();
    assert_eq!(written["destination"], origin);
}

type Action = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

/// A server that answers a chat "busy" (so a retry follows after a wait) when `armed` holds
/// an action, which it runs first. Every other chat gets `reply`.
fn busy_when_armed(reply: &'static str, armed: Action) -> FakeOllama {
    FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/tags" => json_reply(s, 200, &json!({"models": [{"name": "qwen3:8b"}]})),
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/chat" => {
            let action = armed.lock().unwrap().take();
            if let Some(action) = action {
                action();
                json_reply(s, 503, &json!({"error": "server busy"}));
            } else {
                stream_lines(
                    s,
                    &[json!({"message": {"role": "assistant", "content": reply}})],
                );
            }
        }
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

/// [`service`] that retries a busy answer (up to three attempts).
fn retrying(local: &FakeOllama, dir: &TempDir) -> Arc<ChatService> {
    let svc = service(local, dir);
    let mut config = svc.config.clone();
    config.retry.max_attempts = 3;
    Arc::new(ChatService::new(
        ChatStore::open(&dir.0).unwrap(),
        Arc::clone(&svc.settings),
        svc.client.clone(),
        config,
    ))
}

/// The action that turns "Ollama on another computer" off.
fn turn_off(kind: Kind, svc: &ChatService) -> Box<dyn FnOnce() + Send> {
    let settings = Arc::clone(&svc.settings);
    Box::new(move || {
        disconnect(kind, &settings);
    })
}

/// H11: turning the connection off while a Side Chat request waits to retry stops the next
/// attempt. With nothing changed, the retry is sent and answered.
#[test]
fn turning_the_connection_off_during_a_side_chat_retry_stops_the_next_attempt() {
    both_kinds(turning_the_connection_off_during_a_side_chat_retry_stops_the_next_attempt_for);
}

fn turning_the_connection_off_during_a_side_chat_retry_stops_the_next_attempt_for(kind: Kind) {
    let local = server("unused");
    let armed = Action::default();
    let remote = busy_when_armed("remote answer", Arc::clone(&armed));
    let dir = TempDir::new();
    let svc = retrying(&local, &dir);
    let (_, model) = use_remote(kind, &svc, &remote);
    svc.settings
        .update(|s| s.set("model", model.clone()))
        .unwrap();
    let side = side(&svc, &dir);

    // Control: busy once, nothing changed: the retry goes and is answered.
    *armed.lock().unwrap() = Some(Box::new(|| {}));
    let done = side_done(&side, None);
    assert_eq!(done["content"], "remote answer", "{done}");
    assert_eq!(chats(&remote).len(), 2);

    *armed.lock().unwrap() = Some(turn_off(kind, &svc));
    let done = side_done(&side, None);
    assert_eq!(chats(&remote).len(), 3, "only the first attempt reached it");
    assert!(
        done["error"]
            .as_str()
            .unwrap_or_default()
            .contains("changed"),
        "{done}"
    );
}

/// H11: the same for "Summarise older messages…".
#[test]
fn turning_the_connection_off_during_a_summary_retry_stops_the_next_attempt() {
    both_kinds(turning_the_connection_off_during_a_summary_retry_stops_the_next_attempt_for);
}

fn turning_the_connection_off_during_a_summary_retry_stops_the_next_attempt_for(kind: Kind) {
    let local = server("unused");
    let armed = Action::default();
    let remote = busy_when_armed("A short summary.", Arc::clone(&armed));
    let dir = TempDir::new();
    let svc = retrying(&local, &dir);
    let (origin, model) = use_remote(kind, &svc, &remote);
    let (id, _) = send(&svc, None, "Hello", &model).unwrap();
    let chat = svc.store.get(&id).unwrap().unwrap();
    let (first, last) = (
        chat.messages()[0].id().to_owned(),
        chat.messages()[1].id().to_owned(),
    );
    *armed.lock().unwrap() = Some(turn_off(kind, &svc));
    let before = chats(&remote).len();
    let error = svc
        .summarise_to(&id, &first, &last, &model, &origin)
        .unwrap_err();
    assert!(error.contains("changed"), "{error}");
    assert_eq!(chats(&remote).len(), before + 1, "no second attempt");
}

/// One side question without the main chat: the `done` message.
fn side_done(side: &Arc<crate::side_chat::service::SideChatService>, main: Option<&str>) -> Value {
    let (tx, rx) = mpsc::channel();
    let shown = side.destination().unwrap();
    let shown: Value = serde_json::to_value(&shown).unwrap();
    let shown = serde_json::from_value(shown["destination"].clone()).unwrap();
    let question = json!([{ "role": "user", "content": "Side question" }]);
    side.send(
        &question,
        main,
        &shown,
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
    )
    .unwrap();
    loop {
        let event = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        if event["type"] == "done" {
            return event["message"].clone();
        }
    }
}

/// M7: Approve plan is bound to the plan reply. Rust checks it the same way with `check_only`
/// (the page does this before changing the mode): asked about first, refused after "Start
/// fresh" (the recipient could not see the plan), allowed after Include. Nothing is sent or
/// saved by a check, and nothing reaches the other computer on a refusal.
#[test]
fn approving_a_plan_needs_a_recipient_that_can_see_it() {
    both_kinds(approving_a_plan_needs_a_recipient_that_can_see_it_for);
}

fn approving_a_plan_needs_a_recipient_that_can_see_it_for(kind: Kind) {
    let local = server("PLAN: 1. edit main.rs 2. run tests");
    let remote = server("Done.");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "Plan the change", "qwen3:8b").unwrap();
    let plan = svc.store.get(&id).unwrap().unwrap().messages()[1]
        .id()
        .to_owned();
    svc.store
        .update(&id, |c| {
            c.messages_mut()[1].set("agent", JsonValue::from(json!({"planReady": true})));
            true
        })
        .unwrap();
    let (_, model) = use_remote(kind, &svc, &remote);
    let approve = |check_only: bool| {
        let (tx, rx) = mpsc::channel();
        svc.send_message(
            Some(&id),
            "I approve the plan in the preceding reply.",
            &model,
            &[],
            SendOptions {
                approves_plan: Some(&plan),
                check_only,
                ..SendOptions::default()
            },
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .map(|start| (start, rx))
    };
    let error = approve(true).unwrap_err();
    assert_eq!(through(&error), plan);
    svc.choose_history(&id, &model, "fresh", &plan).unwrap();
    let error = approve(true).unwrap_err();
    assert!(error.contains("can't see this plan"), "{error}");
    let error = approve(false).unwrap_err();
    assert!(error.contains("can't see this plan"), "{error}");
    assert!(chats(&remote).is_empty());
    assert_eq!(svc.store.get(&id).unwrap().unwrap().messages().len(), 2);

    svc.choose_history(&id, &model, "include", &plan).unwrap();
    let (checked, _) = approve(true).unwrap();
    assert_eq!(checked["checked"], true);
    assert!(chats(&remote).is_empty(), "a check sends nothing");
    assert_eq!(svc.store.get(&id).unwrap().unwrap().messages().len(), 2);
    let (_, rx) = approve(false).unwrap();
    until_saved(&rx);
    assert!(
        chats(&remote)[0]["messages"]
            .to_string()
            .contains("PLAN: 1.")
    );

    // A plan that is no longer the last reply is refused.
    let error = approve(true).unwrap_err();
    assert!(error.contains("no longer the latest"), "{error}");
}

/// H7: Side Chat's destination names the connection, so the panel's remembered sharing and
/// side messages change with it, and a send checked against the old one is refused.
#[test]
fn side_chat_destination_changes_when_the_connection_is_turned_off_and_on() {
    both_kinds(side_chat_destination_changes_when_the_connection_is_turned_off_and_on_for);
}

fn side_chat_destination_changes_when_the_connection_is_turned_off_and_on_for(kind: Kind) {
    let local = server("unused");
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (_, model) = use_remote(kind, &svc, &remote);
    svc.settings
        .update(|s| s.set("model", model.clone()))
        .unwrap();
    let side = side(&svc, &dir);
    let first: Value = serde_json::to_value(side.destination().unwrap()).unwrap();
    assert!(first["destination"]["connection"].is_string(), "{first}");
    disconnect(kind, &svc.settings);
    use_remote(kind, &svc, &remote);
    let second: Value = serde_json::to_value(side.destination().unwrap()).unwrap();
    assert_eq!(
        first["destination"]["origin"],
        second["destination"]["origin"]
    );
    assert_ne!(
        first["destination"]["connection"],
        second["destination"]["connection"]
    );
    let old = serde_json::from_value(first["destination"].clone()).unwrap();
    let error = side
        .send(
            &json!([{ "role": "user", "content": "Hi" }]),
            None,
            &old,
            Box::new(|_| {}),
        )
        .unwrap_err();
    assert!(error.contains("destination changed"), "{error}");
    assert!(chats(&remote).is_empty());
}

/// H11: a reply to another computer rechecks the chat's history choice before each attempt,
/// so choosing "Start fresh" (Side Chat can ask during a reply) stops a retry that would
/// still carry the included history.
#[test]
fn changing_the_history_choice_during_a_retry_stops_the_next_attempt() {
    both_kinds(changing_the_history_choice_during_a_retry_stops_the_next_attempt_for);
}

fn changing_the_history_choice_during_a_retry_stops_the_next_attempt_for(kind: Kind) {
    let local = server(SECRET);
    let armed = Action::default();
    let remote = busy_when_armed("remote answer", Arc::clone(&armed));
    let dir = TempDir::new();
    let svc = retrying(&local, &dir);
    let (id, _) = send(&svc, None, "Read my secret file", "qwen3:8b").unwrap();
    let (_, model) = use_remote(kind, &svc, &remote);
    let error = send(&svc, Some(&id), "Hello", &model).unwrap_err();
    let local_reply = through(&error);
    svc.choose_history(&id, &model, "include", &local_reply)
        .unwrap();
    let (svc2, id2, model2, reply2) = (
        Arc::clone(&svc),
        id.clone(),
        model.clone(),
        local_reply.clone(),
    );
    *armed.lock().unwrap() = Some(Box::new(move || {
        svc2.choose_history(&id2, &model2, "fresh", &reply2)
            .unwrap();
    }));
    let before = chats(&remote).len();
    let (_, reply) = send(&svc, Some(&id), "Hello", &model).unwrap();
    assert_eq!(chats(&remote).len(), before + 1, "no second attempt");
    assert!(
        reply["error"]
            .as_str()
            .unwrap_or_default()
            .contains("changed"),
        "{reply}"
    );
}

/// Review follow-up: a history choice is for the connection the question named. If the
/// connection is turned off and on while the question is open, the answer is refused and
/// nothing is saved; the next send asks about the new connection.
#[test]
fn a_history_choice_made_while_the_connection_changed_is_not_saved() {
    both_kinds(a_history_choice_made_while_the_connection_changed_is_not_saved_for);
}

fn a_history_choice_made_while_the_connection_changed_is_not_saved_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "Read my secret file", "qwen3:8b").unwrap();
    let (_, model) = use_remote(kind, &svc, &remote);
    let error = send(&svc, Some(&id), "Hello there", &model).unwrap_err();
    let (asked_through, shown) = mark(&error, "(historyChoice ");
    assert!(shown.is_some(), "the mark names the connection: {error}");
    assert_eq!(shown, address(&svc, &model));

    // The dialog is open; the connection is turned off and on again.
    disconnect(kind, &svc.settings);
    let (_, model) = use_remote(kind, &svc, &remote);
    assert_ne!(address(&svc, &model), shown);
    let refused = svc
        .choose_history_for(&id, &model, "include", &asked_through, shown.as_deref())
        .unwrap_err();
    assert!(
        refused.contains("changed while you were choosing"),
        "{refused}"
    );
    assert_eq!(svc.store.get(&id).unwrap().unwrap().get(switch::KEY), None);
    // No connection named at all is refused too.
    assert!(
        svc.choose_history_for(&id, &model, "include", &asked_through, None)
            .is_err()
    );
    assert!(chats(&remote).is_empty(), "nothing was sent");

    // Asked again: that answer names the new connection and is saved.
    let error = send(&svc, Some(&id), "Hello there", &model).unwrap_err();
    let (again, now) = mark(&error, "(historyChoice ");
    svc.choose_history_for(&id, &model, "fresh", &again, now.as_deref())
        .unwrap();
    send(&svc, Some(&id), "Hello there", &model).unwrap();
}

/// Review follow-up: the answer about a question's files is for the connection the question
/// named. After a reconnect it is refused and nothing is sent.
#[test]
fn a_files_answer_made_while_the_connection_changed_sends_nothing() {
    both_kinds(a_files_answer_made_while_the_connection_changed_sends_nothing_for);
}

fn a_files_answer_made_while_the_connection_changed_sends_nothing_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let file = text_upload(&svc, "notes.txt", "FILE-SECRET-8080");
    let (id, _) = send_files(&svc, None, "Read this", "qwen3:8b", &[file]);
    let question = svc.store.get(&id).unwrap().unwrap().messages()[0]
        .id()
        .to_owned();
    let (_, model) = use_remote(kind, &svc, &remote);
    svc.choose_history(&id, &model, "include", &question)
        .unwrap();
    let error = svc.regenerate(&id, &model, Box::new(|_| {})).unwrap_err();
    let (asked, shown) = mark(&error, "(resendFiles ");
    assert_eq!(asked, question);
    assert_eq!(shown, address(&svc, &model));

    disconnect(kind, &svc.settings);
    let (_, model) = use_remote(kind, &svc, &remote);
    svc.choose_history(&id, &model, "include", &question)
        .unwrap();
    let stale = switch::Resend {
        message_id: Some(question.clone()),
        keep: true,
        address: shown,
        files: Some(vec!["notes.txt".into()]),
    };
    let refused = svc
        .regenerate_resending(&id, &model, &stale, Box::new(|_| {}))
        .unwrap_err();
    assert!(
        refused.contains("changed while you were choosing"),
        "{refused}"
    );
    assert!(chats(&remote).is_empty(), "nothing was sent");
    assert_eq!(svc.store.get(&id).unwrap().unwrap().messages().len(), 2);
}

/// Review follow-up (H6): once you chose to send a question's files to a computer, Retry and
/// Regenerate there send them without asking again. A new connection asks again.
#[test]
fn files_you_chose_to_send_to_a_computer_are_not_asked_about_again_there() {
    both_kinds(files_you_chose_to_send_to_a_computer_are_not_asked_about_again_there_for);
}

fn files_you_chose_to_send_to_a_computer_are_not_asked_about_again_there_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let file = text_upload(&svc, "notes.txt", "FILE-SECRET-9191");
    let (id, _) = send_files(&svc, None, "Read this", "qwen3:8b", &[file]);
    let question = svc.store.get(&id).unwrap().unwrap().messages()[0]
        .id()
        .to_owned();
    let (_, model) = use_remote(kind, &svc, &remote);
    svc.choose_history(&id, &model, "include", &question)
        .unwrap();
    let regenerate = |resend: &switch::Resend| {
        let (tx, rx) = mpsc::channel();
        svc.regenerate_resending(
            &id,
            &model,
            resend,
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .map(|_| until_saved(&rx))
    };
    assert!(
        regenerate(&switch::Resend::default()).is_err(),
        "asked the first time"
    );
    regenerate(&switch::Resend {
        message_id: Some(question.clone()),
        keep: true,
        address: address(&svc, &model),
        files: Some(vec!["notes.txt".into()]),
    })
    .unwrap();
    // The next Retry to the same computer and connection doesn't ask.
    regenerate(&switch::Resend::default()).unwrap();
    assert_eq!(chats(&remote).len(), 2);
    assert!(
        chats(&remote)[1]["messages"]
            .to_string()
            .contains("FILE-SECRET-9191")
    );

    // A new connection at the same address asks again.
    disconnect(kind, &svc.settings);
    let (_, model) = use_remote(kind, &svc, &remote);
    svc.choose_history(&id, &model, "include", &question)
        .unwrap();
    let error = svc
        .regenerate_resending(&id, &model, &switch::Resend::default(), Box::new(|_| {}))
        .unwrap_err();
    assert_eq!(files_for(&error), question);
    assert_eq!(chats(&remote).len(), 2);
}

/// Review follow-up: when the connection's record can't be saved (it has no lasting id),
/// a question for that computer is refused before anything is saved, and its files are not
/// marked sent.
#[test]
fn a_connection_without_a_record_saves_no_question() {
    both_kinds(a_connection_without_a_record_saves_no_question_for);
}

fn a_connection_without_a_record_saves_no_question_for(kind: Kind) {
    use observatory_chats::fault::{self, Fault};
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (origin, model) = use_remote(kind, &svc, &remote);
    let (id, _) = send(&svc, None, "First question", &model).unwrap();
    let before = svc.store.get(&id).unwrap().unwrap().messages().len();
    // A record from an older version, with no ids, that can't be updated now.
    let record = svc.settings.file().with_file_name(match kind {
        Kind::Ollama => "remote-ollama-approval.json",
        Kind::Compatible => "compatible-server-approval.json",
    });
    // A host name can't be used at all without the machine it was approved for.
    let peer = (kind == Kind::Compatible).then_some("127.0.0.1");
    std::fs::write(
        &record,
        json!({"origin": origin, "peer_ip": peer}).to_string(),
    )
    .unwrap();
    let _fault = fault::inject(&record, Fault::CrashBeforeRename);
    assert_eq!(address(&svc, &model), None);

    let file = text_upload(&svc, "notes.txt", "FILE-SECRET-4040");
    let attached = [file.clone()];
    let error = svc
        .send_with_files(Some(&id), "Read this", &model, &attached, Box::new(|_| {}))
        .unwrap_err();
    assert!(
        error.contains("could not record this connection"),
        "{error}"
    );
    let setting = match kind {
        Kind::Ollama => "Turn Ollama on another computer off and on again",
        Kind::Compatible => "Turn Your own server off and on again",
    };
    assert!(error.contains(setting), "{error}");
    assert_eq!(
        svc.store.get(&id).unwrap().unwrap().messages().len(),
        before
    );
    let error = svc
        .send_with_files(None, "A new chat", &model, &[], Box::new(|_| {}))
        .unwrap_err();
    assert!(error.contains("could not record"), "{error}");
    assert_eq!(svc.list(None).unwrap().len(), 1, "no chat was created");
    assert!(svc.regenerate(&id, &model, Box::new(|_| {})).is_err());
    assert_eq!(chats(&remote).len(), 1, "nothing more was sent");

    // Once the record can be saved, the same file can still be sent (in a new chat: the new
    // connection id makes the first chat's messages another connection's).
    drop(_fault);
    let (_, saved) = send_files(&svc, None, "Read this", &model, &attached);
    assert_eq!(saved["role"], "assistant");
}

/// Review follow-up (M7): Approve plan's check for a chat that doesn't exist yet creates
/// nothing.
#[test]
fn a_check_without_a_chat_creates_no_chat() {
    let local = server("local answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let check = |plan: Option<&str>| {
        svc.send_message(
            None,
            "Approved. Carry out the plan.",
            "qwen3:8b",
            &[],
            SendOptions {
                approves_plan: plan,
                check_only: true,
                ..SendOptions::default()
            },
            Box::new(|_| {}),
        )
    };
    assert_eq!(check(None).unwrap(), json!({ "checked": true }));
    assert_eq!(
        check(Some("0123456789abcdef")).unwrap_err(),
        switch::PLAN_GONE
    );
    assert!(svc.list(None).unwrap().is_empty(), "no chat was created");
    assert!(local.chat_bodies().is_empty());
}

/// Approve plan with the given options, on `model`.
fn approve_plan(
    svc: &Arc<ChatService>,
    id: &str,
    plan: &str,
    model: &str,
    check_only: bool,
) -> Result<Receiver<Value>, String> {
    let (tx, rx) = mpsc::channel();
    svc.send_message(
        Some(id),
        "I approve the plan in the preceding reply.",
        model,
        &[],
        SendOptions {
            approves_plan: Some(plan),
            check_only,
            ..SendOptions::default()
        },
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
    )
    .map(|_| rx)
}

/// F7 (final review 2026-12-17): a saved summary over the plan means the model would get the
/// summary, not the plan, so Approve plan is refused, here on this PC. Nothing is sent. After
/// Undo the plan itself is in the request body.
#[test]
fn approving_a_summarised_plan_is_refused_until_the_plan_is_sent_again() {
    let local = server("PLAN: 1. edit main.rs 2. run tests");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "Plan the change", "qwen3:8b").unwrap();
    let chat = svc.store.get(&id).unwrap().unwrap();
    let (first, plan) = (
        chat.messages()[0].id().to_owned(),
        chat.messages()[1].id().to_owned(),
    );
    svc.store
        .update(&id, |c| {
            c.messages_mut()[1].set("agent", JsonValue::from(json!({"planReady": true})));
            true
        })
        .unwrap();
    let saved = svc
        .summary_save(&id, &first, &plan, "We talked about a change.", "")
        .unwrap();
    let before = chats(&local).len();
    for check_only in [true, false] {
        let error = approve_plan(&svc, &id, &plan, "qwen3:8b", check_only).unwrap_err();
        assert_eq!(error, switch::PLAN_SUMMARISED);
    }
    assert_eq!(chats(&local).len(), before, "nothing was sent");
    assert_eq!(svc.store.get(&id).unwrap().unwrap().messages().len(), 2);

    let summary = saved["summaries"][0]["id"].as_str().unwrap();
    svc.summary_remove(&id, summary).unwrap();
    let rx = approve_plan(&svc, &id, &plan, "qwen3:8b", false).unwrap();
    until_saved(&rx);
    let body = chats(&local).last().unwrap().to_string();
    assert!(body.contains("PLAN: 1."), "{body}");
    assert!(!body.contains("We talked about a change."));
}

/// Summary provenance (final review 2026-12-17): a chat that only ever used the other computer
/// needs no history question, until a summary is saved here in place of its messages. That text
/// was written on this PC, so the next send asks first and nothing goes until you choose. An
/// earlier choice does not cover a summary saved after it. This PC is never asked.
#[test]
fn a_summary_saved_on_this_pc_needs_a_choice_before_it_goes_to_another_computer() {
    both_kinds(a_summary_saved_on_this_pc_needs_a_choice_before_it_goes_to_another_computer_for);
}

fn a_summary_saved_on_this_pc_needs_a_choice_before_it_goes_to_another_computer_for(kind: Kind) {
    let local = server("local answer");
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (_, model) = use_remote(kind, &svc, &remote);
    let (id, _) = send(&svc, None, "First question", &model).unwrap();
    let (_, _) = send(&svc, Some(&id), "Second question", &model).unwrap();
    assert_eq!(chats(&remote).len(), 2, "its own messages need no choice");
    let chat = svc.store.get(&id).unwrap().unwrap();
    let (first, last) = (
        chat.messages()[0].id().to_owned(),
        chat.messages()[1].id().to_owned(),
    );
    svc.summary_save(&id, &first, &last, "EDITED HERE: my private note.", "")
        .unwrap();

    let error = send(&svc, Some(&id), "Third question", &model).unwrap_err();
    assert!(error.contains("has a summary saved on this PC"), "{error}");
    assert_eq!(through(&error), last);
    assert_eq!(chats(&remote).len(), 2, "nothing was sent");
    assert_eq!(svc.store.get(&id).unwrap().unwrap().messages().len(), 4);

    // This PC never asks.
    send(&svc, Some(&id), "Local question", "qwen3:8b").unwrap();
    assert!(
        chats(&local)
            .last()
            .unwrap()
            .to_string()
            .contains("EDITED HERE")
    );

    // The PC's own messages now need a choice too; Include covers them and the summary.
    let error = send(&svc, Some(&id), "Third question", &model).unwrap_err();
    svc.choose_history(&id, &model, "include", &through(&error))
        .unwrap();
    send(&svc, Some(&id), "Third question", &model).unwrap();
    assert!(
        chats(&remote)
            .last()
            .unwrap()
            .to_string()
            .contains("EDITED HERE")
    );

    // A summary saved after that choice is asked about again.
    let chat = svc.store.get(&id).unwrap().unwrap();
    let n = chat.messages().len();
    let (first, last) = (
        chat.messages()[n - 2].id().to_owned(),
        chat.messages()[n - 1].id().to_owned(),
    );
    svc.summary_save(&id, &first, &last, "A SECOND NOTE.", "")
        .unwrap();
    let sent = chats(&remote).len();
    let error = send(&svc, Some(&id), "Fourth question", &model).unwrap_err();
    assert!(error.contains("has a summary saved on this PC"), "{error}");
    assert_eq!(through(&error), last);
    assert_eq!(chats(&remote).len(), sent, "nothing was sent");

    // Start fresh leaves the summary out with the messages it stands for.
    svc.choose_history(&id, &model, "fresh", &last).unwrap();
    send(&svc, Some(&id), "Fourth question", &model).unwrap();
    let body = chats(&remote).last().unwrap().to_string();
    assert!(
        !body.contains("A SECOND NOTE.") && !body.contains("EDITED HERE"),
        "{body}"
    );
}

/// F10 (final review 2026-12-17): "Get a reply on another computer" for an unanswered local
/// question with a file asks about history, then about the file. Cancelling the file question
/// puts the history choice back (the page sends `undo`), so an ordinary Send afterwards asks
/// again and the file is not sent. Without the undo it would go through history.
#[test]
fn cancelling_the_files_question_puts_the_history_choice_back() {
    both_kinds(cancelling_the_files_question_puts_the_history_choice_back_for);
}

fn cancelling_the_files_question_puts_the_history_choice_back_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let file = text_upload(&svc, "plan.txt", "FILE-SECRET-4411");
    let (id, _) = send_files(&svc, None, "ORPHAN question", "qwen3:8b", &[file]);
    svc.store
        .update(&id, |c| {
            c.messages_mut().pop(); // the reply was never saved
            true
        })
        .unwrap();
    let question = svc.store.get(&id).unwrap().unwrap().messages()[0]
        .id()
        .to_owned();
    let (_, model) = use_remote(kind, &svc, &remote);
    let shown = address(&svc, &model);

    // Without the undo, the choice saved for the first question stays: that is the problem.
    let control = |undo: bool| {
        let error = svc.regenerate(&id, &model, Box::new(|_| {})).unwrap_err();
        assert_eq!(through(&error), question);
        svc.choose_history(&id, &model, "include", &question)
            .unwrap();
        let error = svc.regenerate(&id, &model, Box::new(|_| {})).unwrap_err();
        assert_eq!(files_for(&error), question, "then the files question");
        // Cancel on the files question.
        if undo {
            let undone = svc
                .choose_history_for(&id, &model, "undo", &question, shown.as_deref())
                .unwrap();
            assert_eq!(undone["undone"], true);
        }
    };
    control(false);
    assert!(
        svc.store
            .get(&id)
            .unwrap()
            .unwrap()
            .get(switch::KEY)
            .is_some(),
        "Include is still saved"
    );
    svc.store
        .update(&id, |c| {
            c.remove(switch::KEY);
            true
        })
        .unwrap();

    control(true);
    assert!(
        svc.store
            .get(&id)
            .unwrap()
            .unwrap()
            .get(switch::KEY)
            .is_none(),
        "nothing is left saved"
    );
    let error = send(&svc, Some(&id), "Hello there", &model).unwrap_err();
    assert_eq!(through(&error), question, "an ordinary Send asks again");
    assert!(chats(&remote).is_empty(), "nothing was sent, file or text");

    // Undo is once only, for the latest choice and the same connection.
    svc.choose_history(&id, &model, "fresh", &question).unwrap();
    svc.choose_history(&id, &model, "include", &question)
        .unwrap();
    assert!(
        svc.choose_history_for(&id, &model, "undo", &question, Some("0000000000000000"))
            .unwrap_err()
            .contains("changed while you were choosing")
    );
    svc.choose_history_for(&id, &model, "undo", &question, shown.as_deref())
        .unwrap();
    let again = svc
        .choose_history_for(&id, &model, "undo", &question, shown.as_deref())
        .unwrap();
    assert_eq!(again["undone"], false);
    send(&svc, Some(&id), "Hello there", &model).unwrap();
    let text = chats(&remote)[0]["messages"].to_string();
    assert!(
        !text.contains("ORPHAN") && !text.contains("FILE-SECRET"),
        "Start fresh came back: {text}"
    );
}

/// Answers the history question with `choice` and sends again, so the chat has a choice saved
/// for the computer behind `model`.
fn choose_and_send(svc: &Arc<ChatService>, id: &str, model: &str, choice: &str) {
    let error = send(svc, Some(id), "Hello", model).unwrap_err();
    svc.choose_history(id, model, choice, &through(&error))
        .unwrap();
    send(svc, Some(id), "Hello", model).unwrap();
}

/// "Ask next time": `forget` deletes only this chat's choice for the connection in use now.
/// Other chats and the choice for another computer stay, an undo can't bring it back, and the
/// next request there asks again and sends nothing until answered.
#[test]
fn ask_next_time_forgets_only_this_chats_choice_for_this_connection() {
    both_kinds(ask_next_time_forgets_only_this_chats_choice_for_this_connection_for);
}

fn ask_next_time_forgets_only_this_chats_choice_for_this_connection_for(kind: Kind) {
    let local = server(SECRET);
    let first = server("first answer");
    let second = server("second answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (a, _) = send(&svc, None, "Read my secret file", "qwen3:8b").unwrap();
    let (b, _) = send(&svc, None, "Read my secret file too", "qwen3:8b").unwrap();
    let (first_origin, model) = use_remote(kind, &svc, &first);
    choose_and_send(&svc, &a, &model, "include");
    let (second_origin, model) = use_remote(kind, &svc, &second);
    choose_and_send(&svc, &a, &model, "fresh");
    choose_and_send(&svc, &b, &model, "include");
    let shown = address(&svc, &model);

    // What the control shows for chat A on the second computer.
    let saved = svc
        .choose_history_for(&a, &model, "saved", "", None)
        .unwrap();
    assert_eq!(saved["saved"]["choice"], "fresh");
    assert_eq!(saved["saved"]["origin"], second_origin.as_str());
    assert_eq!(saved["saved"]["address"].as_str(), shown.as_deref());
    assert!(saved["saved"]["throughAt"].is_string(), "{saved}");
    assert!(saved["saved"]["at"].is_string(), "{saved}");
    let through_a = saved["saved"]["through"].as_str().unwrap().to_owned();

    // A connection that changed since the control was drawn: nothing is removed.
    let stale = svc.choose_history_for(&a, &model, "forget", "", Some("00000000000000aa"));
    assert!(stale.unwrap_err().contains("changed"), "a stale connection");
    assert!(
        !svc.choose_history_for(&a, &model, "saved", "", None)
            .unwrap()["saved"]
            .is_null()
    );

    let forgot = svc
        .choose_history_for(&a, &model, "forget", "", shown.as_deref())
        .unwrap();
    assert_eq!(forgot["forgotten"], true);
    assert_eq!(forgot["origin"], second_origin.as_str());
    assert!(
        svc.choose_history_for(&a, &model, "saved", "", None)
            .unwrap()["saved"]
            .is_null()
    );
    // Twice: nothing left to forget, and no error.
    let again = svc
        .choose_history_for(&a, &model, "forget", "", shown.as_deref())
        .unwrap();
    assert_eq!(again["forgotten"], false);
    // The undo backup went with it: undo puts nothing back.
    let undone = svc
        .choose_history_for(&a, &model, "undo", &through_a, shown.as_deref())
        .unwrap();
    assert_eq!(undone["undone"], false);
    assert!(
        svc.choose_history_for(&a, &model, "saved", "", None)
            .unwrap()["saved"]
            .is_null()
    );

    // Chat B and chat A's choice for the first computer are untouched.
    assert_eq!(
        svc.choose_history_for(&b, &model, "saved", "", None)
            .unwrap()["saved"]["choice"],
        "include"
    );
    let stored = svc.store.get(&a).unwrap().unwrap();
    let all = stored.get(switch::KEY).unwrap().to_serde_json();
    assert_eq!(all[first_origin.as_str()]["choice"], "include", "{all}");
    assert!(all.get(second_origin.as_str()).is_none(), "{all}");

    // The next request from chat A asks again, and nothing reaches the second computer.
    let before = chats(&second).len();
    let error = send(&svc, Some(&a), "Hello again", &model).unwrap_err();
    assert!(error.contains("historyChoice"), "{error}");
    assert_eq!(chats(&second).len(), before, "nothing was sent");
    // Chat B still sends without asking.
    send(&svc, Some(&b), "Hello again", &model).unwrap();
    assert_eq!(chats(&second).len(), before + 1);
}

/// `saved` shows nothing for a model on this PC or a chat with no choice, and `forget` is
/// refused for a model on this PC.
#[test]
fn saved_and_forget_with_nothing_saved() {
    both_kinds(saved_and_forget_with_nothing_saved_for);
}

fn saved_and_forget_with_nothing_saved_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (id, _) = send(&svc, None, "Hello", "qwen3:8b").unwrap();
    let saved = svc
        .choose_history_for(&id, "qwen3:8b", "saved", "", None)
        .unwrap();
    assert!(saved["saved"].is_null());
    assert!(
        svc.choose_history_for(&id, "qwen3:8b", "forget", "", None)
            .is_err()
    );
    let (_, model) = use_remote(kind, &svc, &remote);
    assert!(
        svc.choose_history_for(&id, &model, "saved", "", None)
            .unwrap()["saved"]
            .is_null()
    );
    let forgot = svc
        .choose_history_for(&id, &model, "forget", "", address(&svc, &model).as_deref())
        .unwrap();
    assert_eq!(forgot["forgotten"], false);
}

/// S15: like [`send`], for Try again on `reply`.
fn again(svc: &Arc<ChatService>, id: &str, reply: &str, model: &str) -> Result<Value, String> {
    let (tx, rx) = mpsc::channel();
    svc.try_again(
        id,
        Some(reply),
        model,
        &switch::Resend::default(),
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
    )?;
    Ok(until_saved(&rx))
}

fn shown_ids(svc: &ChatService, id: &str) -> Vec<String> {
    let chat = svc.store.get(id).unwrap().unwrap();
    chat.messages().iter().map(|m| m.id().to_owned()).collect()
}

/// S15: Try again and Edit inside a summarised part send only what comes before that point. The
/// summary reaches past it, so it neither applies nor needs a choice.
#[test]
fn try_again_and_edit_inside_a_summarised_part_work_on_another_computer() {
    both_kinds(try_again_and_edit_inside_a_summarised_part_work_on_another_computer_for);
}

fn try_again_and_edit_inside_a_summarised_part_work_on_another_computer_for(kind: Kind) {
    let local = server("local answer");
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (_, model) = use_remote(kind, &svc, &remote);
    let (id, _) = send(&svc, None, "First question", &model).unwrap();
    send(&svc, Some(&id), "Second question", &model).unwrap();
    send(&svc, Some(&id), "Third question", &model).unwrap();
    let ids = shown_ids(&svc, &id);
    svc.summary_save(&id, &ids[0], &ids[3], "LOCAL NOTE", "")
        .unwrap();
    let last_body = || chats(&remote).last().unwrap()["messages"].to_string();

    // The first reply, and the second one: both are inside the summary.
    again(&svc, &id, &ids[1], &model).unwrap();
    let text = last_body();
    assert!(text.contains("First question"), "{text}");
    assert!(!text.contains("LOCAL NOTE") && !text.contains("Second question"));
    svc.show_branch(&id, &ids[5]).unwrap();
    again(&svc, &id, &ids[3], &model).unwrap();
    let text = last_body();
    assert!(text.contains("Second question"), "{text}");
    assert!(!text.contains("LOCAL NOTE") && !text.contains("Third question"));

    // Edit: the first question (nothing comes before it) and the second.
    for (at, words) in [(0, "First, edited"), (2, "Second, edited")] {
        svc.show_branch(&id, &ids[5]).unwrap();
        let (tx, rx) = mpsc::channel();
        svc.edit(
            &id,
            &ids[at],
            words,
            &model,
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .unwrap();
        until_saved(&rx);
        let text = last_body();
        assert!(text.contains(words), "{text}");
        assert!(!text.contains("LOCAL NOTE") && !text.contains("Third question"));
    }
    // Shown whole again, the summary counts again: it still needs its choice.
    svc.show_branch(&id, &ids[5]).unwrap();
    let error = send(&svc, Some(&id), "Fourth question", &model).unwrap_err();
    assert!(error.contains("has a summary saved on this PC"), "{error}");
    assert_eq!(through(&error), ids[3]);
}

/// S15: text of a version that is not shown never reaches another computer: not on Try again on
/// an earlier reply, and not after switching.
#[test]
fn hidden_text_never_reaches_another_computer() {
    both_kinds(hidden_text_never_reaches_another_computer_for);
}

fn hidden_text_never_reaches_another_computer_for(kind: Kind) {
    let local = server(SECRET);
    let remote = server("remote answer");
    let dir = TempDir::new();
    let svc = service(&local, &dir);
    let (_, model) = use_remote(kind, &svc, &remote);
    let (id, _) = send(&svc, None, "Shared question", &model).unwrap();
    send(&svc, Some(&id), "HIDDEN-LATER question", &model).unwrap();
    // Written on this PC, in the part that is about to be hidden.
    send(&svc, Some(&id), "LOCAL-ONLY question", "qwen3:8b").unwrap();
    let old = shown_ids(&svc, &id);
    let clean = |body: &Value| {
        let text = body.to_string();
        for hidden in ["HIDDEN-LATER", "LOCAL-ONLY", "4217"] {
            assert!(!text.contains(hidden), "{hidden} was sent: {text}");
        }
    };
    let sent = chats(&remote).len();
    // Nothing shown before the first reply is this PC's, so nothing needs a choice.
    again(&svc, &id, &old[1], &model).unwrap();
    send(&svc, Some(&id), "NEW-LINE question", &model).unwrap();
    let bodies = chats(&remote);
    assert_eq!(bodies.len(), sent + 2);
    bodies[sent..].iter().for_each(clean);
    let new = shown_ids(&svc, &id);

    // The old line again: its own text needs the choice, and the new line stays out.
    svc.show_branch(&id, &old[5]).unwrap();
    let error = send(&svc, Some(&id), "After the switch", &model).unwrap_err();
    assert_eq!(through(&error), old[5]);
    assert_eq!(chats(&remote).len(), sent + 2, "nothing was sent");
    svc.choose_history(&id, &model, "include", &old[5]).unwrap();
    send(&svc, Some(&id), "After the switch", &model).unwrap();
    let text = chats(&remote).last().unwrap().to_string();
    assert!(
        text.contains("HIDDEN-LATER") && !text.contains("NEW-LINE"),
        "{text}"
    );

    // That choice was about the old line; the new line still sends only its own text.
    svc.show_branch(&id, new.last().unwrap()).unwrap();
    send(&svc, Some(&id), "On the new line", &model).unwrap();
    clean(chats(&remote).last().unwrap());
}
