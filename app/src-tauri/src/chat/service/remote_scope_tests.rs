//! F3 (final review 2026-12-17): a folder removed from the workspace while a reply on another
//! computer is running ends that reply, even when the folder is added back before the next
//! request and another folder is still allowed. What was already read from it is never sent.

use super::ChatService;
use crate::permissions::confirm::Confirmation;
use crate::permissions::model::Capability;
use crate::remote_ollama;
use crate::test_support::{FakeOllama, TempDir, json_reply, show_reply_with, stream_lines};
use observatory_chats::{ChatStore, JsonValue, SettingsStore};
use observatory_ollama::{OllamaClient, RetryPolicy, StreamConfig};
use serde_json::{Value, json};
use std::fs;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

struct Folders {
    a: String,
    b: String,
    _root: TempDir,
}

fn folders() -> Folders {
    let root = TempDir::in_workspace();
    let a = root.0.join("alpha");
    let b = root.0.join("beta");
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    fs::write(a.join("a.txt"), "The alpha secret is 4217.\n").unwrap();
    fs::write(b.join("b.txt"), "The beta note is 5309.\n").unwrap();
    Folders {
        a: a.display().to_string(),
        b: b.display().to_string(),
        _root: root,
    }
}

fn tool_messages(body: &Value) -> usize {
    body["messages"]
        .as_array()
        .map_or(0, |m| m.iter().filter(|m| m["role"] == "tool").count())
}

/// Asks for a file in A, then one in B, in one reply; answers once it has the results.
fn remote_model(f: &Folders) -> FakeOllama {
    let (a, b) = (
        format!("{}/a.txt", f.a.replace('\\', "/")),
        format!("{}/b.txt", f.b.replace('\\', "/")),
    );
    FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/tags" => json_reply(s, 200, &json!({"models": [{"name": "qwen3:8b"}]})),
        "/api/show" => json_reply(s, 200, &show_reply_with(&["completion", "tools"])),
        "/api/chat" if tool_messages(&req.body) == 0 => stream_lines(
            s,
            &[
                json!({"message": {"role": "assistant", "content": "", "tool_calls": [
                    {"function": {"name": "read_file", "arguments": {"path": a}}},
                    {"function": {"name": "read_file", "arguments": {"path": b}}},
                ]}}),
            ],
        ),
        "/api/chat" => stream_lines(
            s,
            &[json!({"message": {"role": "assistant", "content": "done"}})],
        ),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

fn service(local: &FakeOllama, data: &TempDir) -> Arc<ChatService> {
    let config = StreamConfig {
        first_byte_timeout: Duration::from_secs(5),
        stall_timeout: Duration::from_secs(10),
        retry: RetryPolicy {
            max_attempts: 1,
            initial_delay: Duration::from_millis(10),
            multiplier: 1.0,
            max_delay: Duration::from_millis(10),
        },
        ..StreamConfig::default()
    };
    Arc::new(ChatService::new(
        ChatStore::open(&data.0).unwrap(),
        Arc::new(SettingsStore::open(&data.0).unwrap()),
        OllamaClient::new(local.addr).unwrap(),
        config,
    ))
}

/// Coding with A and B, the other computer allowed to read both. Returns its model id.
fn remote_coding(svc: &ChatService, f: &Folders, remote: &FakeOllama) -> String {
    let store = svc.settings_store();
    store
        .update(|s| {
            s.set("mode", "developer");
            s.set("askBeforeLookup", true);
            s.set(
                "allowedFolders",
                JsonValue::Array(vec![f.a.clone().into(), f.b.clone().into()]),
            );
        })
        .unwrap();
    let origin = format!("http://{}", remote.addr);
    let settings = remote_ollama::save(&store, &json!({"address": origin}), |_| {
        Confirmation::Confirmed
    })
    .unwrap();
    remote_ollama::save_workspace(&store, &origin, Capability::Read, true, |_| {
        Confirmation::Confirmed
    })
    .unwrap();
    let config = remote_ollama::Config::read(&settings).unwrap();
    remote_ollama::remote_catalog(&store, &config).unwrap()[0]
        .id
        .clone()
}

fn start(svc: &Arc<ChatService>, model: &str) -> (Receiver<Value>, String) {
    let (tx, rx) = mpsc::channel();
    let started = svc
        .send(
            None,
            "What do the files say?",
            model,
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .unwrap();
    (rx, started["chat"]["id"].as_str().unwrap().to_owned())
}

/// Answers each lookup question with Allow, running `before_second` before the second answer
/// (the first file has been read by then). Returns the final message.
fn run(
    svc: &Arc<ChatService>,
    rx: &Receiver<Value>,
    chat: &str,
    mut before_second: impl FnMut(),
) -> Value {
    let mut asked = 0;
    loop {
        let event = rx
            .recv_timeout(Duration::from_secs(30))
            .expect("an event within 30 s");
        if event["type"] == "saved" {
            return event["message"].clone();
        }
        let lookup = &event["lookup"];
        if lookup["status"] == "asking" {
            asked += 1;
            if asked == 2 {
                before_second();
            }
            let id = lookup["id"].as_str().unwrap();
            assert!(svc.answer_lookup(chat, id, true).unwrap());
        }
    }
}

#[test]
fn a_folder_removed_and_added_back_mid_reply_ends_the_remote_reply() {
    let local = FakeOllama::start(|_, s| json_reply(s, 404, &json!({"error": "unused"})));
    let f = folders();
    let remote = remote_model(&f);
    let data = TempDir::new();
    let svc = service(&local, &data);
    let model = remote_coding(&svc, &f, &remote);

    // Control: nothing changes, so both results go back and the reply finishes.
    let (rx, chat) = start(&svc, &model);
    let message = run(&svc, &rx, &chat, || {});
    assert_eq!(message["content"], "done", "{message}");
    let bodies = remote.chat_bodies();
    assert_eq!(bodies.len(), 2);
    assert!(bodies[1].to_string().contains("4217"));

    // A is removed and added back (a local confirmation only) while B's read waits.
    let before = remote.chat_bodies().len();
    let (rx, chat) = start(&svc, &model);
    let store = svc.settings_store();
    let message = run(&svc, &rx, &chat, || {
        crate::dev::service::folder_remove(&store, &json!({"path": f.a})).unwrap();
        crate::dev::service::folder_add(&store, &json!({"path": f.a})).unwrap();
    });
    assert_eq!(
        remote.chat_bodies().len(),
        before + 1,
        "only the first request reached the other computer"
    );
    assert!(
        !remote
            .chat_bodies()
            .iter()
            .skip(before)
            .any(|b| b.to_string().contains("4217")),
        "A's contents were never sent"
    );
    assert_ne!(message["content"], "done", "{message}");

    // B is still allowed and A is not: a new reply can read B only.
    let settings = store.get().unwrap();
    let access = remote_ollama::Destination::from_id(&store, &settings, &svc.client, &model)
        .unwrap()
        .workspace_access(&store, &settings)
        .unwrap();
    assert!(access.includes(Capability::Read, &f.b));
    assert!(!access.includes(Capability::Read, &f.a));
}
