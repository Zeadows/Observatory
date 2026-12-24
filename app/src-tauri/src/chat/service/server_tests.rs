//! Stage 7: whole replies from a compatible server (the OpenAI chat API), on this PC and on
//! another computer, with a fake server. The protocol itself is tested in the crate
//! (`compat_tests.rs`); this checks what the app builds on it.

use super::ChatService;
use crate::permissions::confirm::Confirmation;
use crate::permissions::model::Capability;
use crate::remote_ollama::{self, Config, Kind, TEST_COMPUTER};
use crate::test_support::{FakeOllama, TempDir, json_reply, show_reply, sse_reply, stream_lines};
use observatory_chats::{ChatStore, JsonValue, SettingsStore};
use observatory_ollama::{OllamaClient, RetryPolicy, StreamConfig};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

const CHAT: &str = "/v1/chat/completions";
const MODEL: &str = "/models/Sample-8B.gguf";

fn delta(delta: Value) -> Value {
    json!({"choices": [{"index": 0, "delta": delta, "finish_reason": null}]})
}

fn finish(reason: &str) -> Value {
    json!({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]})
}

fn text_reply(text: &str) -> Vec<Value> {
    vec![delta(json!({"content": text})), finish("stop")]
}

/// llama-server's last event: its counts and timings.
fn counts(prompt: u64, cached: u64) -> Value {
    json!({
        "choices": [],
        "usage": {"prompt_tokens": prompt, "completion_tokens": 5, "total_tokens": prompt + 5},
        "timings": {"cache_n": cached, "prompt_n": prompt - cached, "prompt_ms": 20.0,
                    "predicted_n": 5, "predicted_ms": 100.0, "predicted_per_second": 50.0},
    })
}

/// A server with one model. `props`: llama-server's `/props`, or `None` for a server without it.
fn server(
    props: Option<Value>,
    answer: impl Fn(&Value) -> Vec<Value> + Send + Sync + 'static,
) -> FakeOllama {
    FakeOllama::start(move |req, s| match req.path.split('?').next().unwrap() {
        "/v1/models" => json_reply(s, 200, &json!({"object": "list", "data": [{"id": MODEL}]})),
        "/props" if props.is_some() => json_reply(s, 200, props.as_ref().unwrap()),
        CHAT => sse_reply(s, &answer(&req.body)),
        _ => json_reply(s, 404, &json!({"error": {"message": "not found"}})),
    })
}

fn llama_props() -> Option<Value> {
    Some(json!({
        "default_generation_settings": {"n_ctx": 16384},
        "total_slots": 1,
        "model_path": MODEL,
        "chat_template": "{% if enable_thinking %}<think>{% endif %}{{ tools }}",
        "modalities": {"vision": false, "audio": false},
        "build_info": "b1-test",
    }))
}

/// This PC's Ollama, which must hear nothing about a chat with the server.
fn ollama() -> FakeOllama {
    FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/version" => json_reply(s, 200, &json!({"version": "0.12.3"})),
        "/api/tags" => json_reply(s, 200, &json!({"models": [{"name": "qwen3:8b"}]})),
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/chat" => stream_lines(
            s,
            &[json!({"message": {"role": "assistant", "content": "from Ollama"}})],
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

/// Connects the server at `origin` and returns its model's id.
fn connect(svc: &ChatService, origin: &str) -> String {
    let settings = remote_ollama::save_server(&svc.settings, &json!({"address": origin}), |_| {
        Confirmation::Confirmed
    })
    .unwrap();
    let config = Config::of(Kind::Compatible, &settings).unwrap();
    let models = remote_ollama::remote_catalog(&svc.settings, &config).unwrap();
    assert_eq!(models.len(), 1);
    assert!(models[0].server);
    models[0].id.clone()
}

fn here(fake: &FakeOllama) -> String {
    format!("http://{}", fake.addr)
}

/// The same fake server, reached as another computer.
fn elsewhere(fake: &FakeOllama) -> String {
    format!("http://{TEST_COMPUTER}:{}", fake.addr.port())
}

/// Sends `text`, allowing every lookup that asks, and returns the chat's id and saved reply.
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
    loop {
        let event: Value = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("an event within 20 s");
        if event["type"] == "saved" {
            return Ok((id, event["message"].clone()));
        }
        if event["lookup"]["status"] == "asking" {
            let lookup = event["lookup"]["id"].as_str().unwrap();
            assert!(svc.answer_lookup(&id, lookup, true).unwrap());
        }
    }
}

/// "Copy request (JSON)" gives exactly what the server received, for every round.
fn rebuilt_matches(svc: &ChatService, chat: &str, message: &Value, sent: &[Value]) {
    let body = svc
        .request_body(chat, message["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(body["exact"], true, "{body}");
    let rounds = body["rounds"].as_array().unwrap();
    assert_eq!(rounds.len(), sent.len());
    for (round, sent) in rounds.iter().zip(sent) {
        let rebuilt: Value = serde_json::from_str(round["json"].as_str().unwrap()).unwrap();
        assert_eq!(&rebuilt, sent);
    }
}

#[test]
fn a_reply_from_a_server_on_this_pc_is_recorded_as_that_servers() {
    let local = ollama();
    let fake = server(llama_props(), |_| {
        vec![
            delta(json!({"role": "assistant", "content": null})),
            delta(json!({"reasoning_content": "Thinking it over."})),
            delta(json!({"content": "Hello "})),
            delta(json!({"content": "there"})),
            finish("stop"),
            counts(20, 12),
        ]
    });
    let data = TempDir::new();
    let svc = service(&local, &data);
    let model = connect(&svc, &here(&fake));
    // Saved for this model by an older choice: never sent, and not the context that counts.
    svc.settings
        .update(|s| {
            s.set(
                "perModel",
                json!({ model.clone(): {"options": {"num_ctx": 2048, "temperature": 0.5}} }),
            )
        })
        .unwrap();
    let (chat, message) = send(&svc, None, "Hi", &model).unwrap();

    assert_eq!(message["content"], "Hello there", "{message}");
    assert_eq!(message["thinking"], "Thinking it over.");
    let record = &message["request"];
    assert_eq!(record["api"], "openai");
    assert_eq!(record["destination"], here(&fake));
    assert_eq!(record["model"], MODEL);
    assert_eq!(record["estimate"]["effective"], 16384);
    assert_eq!(record["estimate"]["source"], "server");
    assert_eq!(record["rounds"][0]["promptTokens"], 20);
    assert_eq!(record["rounds"][0]["cachedTokens"], 12);
    assert_eq!(record["rounds"][0]["outputTokens"], 5);
    assert_eq!(
        message["stats"]["decodeTokensPerSec"], 50.0,
        "{}",
        message["stats"]
    );

    let sent = fake.bodies(CHAT);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["model"], MODEL);
    assert_eq!(sent[0]["temperature"], 0.5);
    assert_eq!(
        sent[0]["chat_template_kwargs"],
        json!({"enable_thinking": false})
    );
    for ollamas in [
        "options",
        "num_ctx",
        "think",
        "keep_alive",
        "truncate",
        "shift",
    ] {
        assert!(sent[0].get(ollamas).is_none(), "{ollamas}: {}", sent[0]);
    }
    rebuilt_matches(&svc, &chat, &message, &sent);
    assert!(local.chat_bodies().is_empty(), "Ollama was not used");
    assert!(fake.bodies("/api/chat").is_empty() && fake.bodies("/api/show").is_empty());
    assert!(
        !svc.settings
            .file()
            .with_file_name("compatible-server-approval.json")
            .exists()
    );
}

#[test]
fn a_server_without_props_or_counts_uses_the_setting_and_reports_nothing_as_zero() {
    let local = ollama();
    let fake = server(None, |_| text_reply("Hello"));
    let data = TempDir::new();
    let svc = service(&local, &data);
    let model = connect(&svc, &here(&fake));
    let settings = remote_ollama::save_server(
        &svc.settings,
        &json!({"address": here(&fake), "contextLength": 6000}),
        |_| unreachable!(),
    );
    settings.unwrap();
    let (_, message) = send(&svc, None, "Hi", &model).unwrap();
    assert_eq!(message["content"], "Hello", "{message}");
    let record = &message["request"];
    assert_eq!(record["estimate"]["effective"], 6000);
    assert_eq!(record["estimate"]["source"], "setting");
    assert_eq!(record["think"], Value::Null, "no thinking switch is known");
    let round = &record["rounds"][0];
    for key in [
        "promptTokens",
        "cachedTokens",
        "outputTokens",
        "evalMs",
        "promptEvalMs",
    ] {
        assert!(round.get(key).is_none_or(Value::is_null), "{key}: {round}");
    }
    for key in ["promptTokens", "outputTokens", "decodeTokensPerSec"] {
        let value = &message["stats"][key];
        assert!(value.is_null(), "{key}: {value}");
    }
}

/// A Coding chat: `read_file` in pieces, its result sent back, then the answer.
fn reads(path: String) -> impl Fn(&Value) -> Vec<Value> {
    move |body| {
        let has_result = body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["role"] == "tool");
        if has_result {
            return text_reply("done");
        }
        let arguments = json!({ "path": path }).to_string();
        let (a, b) = arguments.split_at(arguments.len() / 2);
        vec![
            delta(
                json!({"tool_calls": [{"index": 0, "id": "abc", "type": "function",
                "function": {"name": "read_file", "arguments": a}}]}),
            ),
            delta(json!({"tool_calls": [{"index": 0, "function": {"arguments": b}}]})),
            finish("tool_calls"),
        ]
    }
}

fn coding(svc: &ChatService) -> (TempDir, String) {
    let folder = TempDir::in_workspace();
    std::fs::write(folder.0.join("a.txt"), "The code is 4217.\n").unwrap();
    svc.settings
        .update(|s| {
            s.set("mode", "developer");
            s.set(
                "allowedFolders",
                JsonValue::Array(vec![folder.0.display().to_string().into()]),
            );
        })
        .unwrap();
    let file = folder.0.join("a.txt").display().to_string();
    (folder, file.replace('\\', "/"))
}

#[test]
fn a_server_on_this_pc_can_use_the_coding_tools_as_ollama_can() {
    let local = ollama();
    let data = TempDir::new();
    let svc = service(&local, &data);
    let (_folder, file) = coding(&svc);
    let fake = server(llama_props(), reads(file));
    let model = connect(&svc, &here(&fake));
    let (chat, message) = send(&svc, None, "What does it say?", &model).unwrap();
    assert_eq!(message["content"], "done", "{message}");
    let sent = fake.bodies(CHAT);
    assert_eq!(sent.len(), 2);
    assert!(sent[0]["tools"].as_array().is_some_and(|t| !t.is_empty()));
    let messages = sent[1]["messages"].as_array().unwrap();
    let result = messages.iter().find(|m| m["role"] == "tool").unwrap();
    assert!(result["content"].as_str().unwrap().contains("4217"));
    let call = messages
        .iter()
        .find(|m| m["tool_calls"].is_array())
        .unwrap();
    assert_eq!(call["tool_calls"][0]["id"], result["tool_call_id"]);
    assert!(call["tool_calls"][0]["function"]["arguments"].is_string());
    rebuilt_matches(&svc, &chat, &message, &sent);
}

/// Arguments that are not JSON get the app's own correction, and the model can try again.
#[test]
fn a_broken_tool_call_is_corrected_not_run() {
    let local = ollama();
    let fake = server(llama_props(), |body| {
        let has_result = body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["role"] == "tool");
        if has_result {
            return text_reply("I gave up");
        }
        vec![
            delta(json!({"tool_calls": [{"index": 0, "id": "x",
                "function": {"name": "read_file", "arguments": "{\"path\": "}}]})),
            finish("tool_calls"),
        ]
    });
    let data = TempDir::new();
    let svc = service(&local, &data);
    let _folder = coding(&svc);
    let model = connect(&svc, &here(&fake));
    let (_, message) = send(&svc, None, "Read it", &model).unwrap();
    assert_eq!(message["content"], "I gave up", "{message}");
    assert_eq!(
        message["request"]["rounds"][0]["results"][0]["status"], "corrected",
        "{}",
        message["request"]["rounds"][0]
    );
}

/// Workspace files go to a server on another computer only after its own approval.
#[test]
fn a_server_on_another_computer_reads_the_workspace_only_once_allowed() {
    let local = ollama();
    let data = TempDir::new();
    let svc = service(&local, &data);
    let (_folder, file) = coding(&svc);
    let fake = server(llama_props(), reads(file));
    let origin = elsewhere(&fake);
    let model = connect(&svc, &origin);
    assert!(remote_ollama::is_remote(&model) && remote_ollama::is_server(&model));

    // Sent and answered, with no workspace tools offered. This fake asks for the file anyway.
    let (_, refused) = send(&svc, None, "What does it say?", &model).unwrap();
    let first = fake.bodies(CHAT);
    assert!(!first.is_empty(), "the message itself arrived: {refused}");
    assert!(first[0].to_string().contains("What does it say?"));
    assert!(first.iter().all(|b| b.get("tools").is_none()), "{first:?}");
    let leaked = |bodies: &[Value]| bodies.iter().any(|b| b.to_string().contains("4217"));
    assert!(!leaked(&fake.bodies(CHAT)), "nothing was read for it");

    remote_ollama::save_workspace_for(
        Kind::Compatible,
        &svc.settings,
        &origin,
        Capability::Read,
        true,
        |_| Confirmation::Confirmed,
    )
    .unwrap();
    let (_, message) = send(&svc, None, "What does it say?", &model).unwrap();
    assert_eq!(message["content"], "done", "{message}");
    assert!(leaked(&fake.bodies(CHAT)));
    assert_eq!(message["request"]["destination"], origin);
}

/// Moving a chat to a server on another computer asks about its earlier messages, as moving it
/// to Ollama there does. A server on this PC does not: nothing leaves the PC.
#[test]
fn earlier_messages_ask_before_going_to_a_server_on_another_computer() {
    let local = ollama();
    let fake = server(None, |_| text_reply("Hello"));
    let data = TempDir::new();
    let svc = service(&local, &data);
    let (chat, _) = send(&svc, None, "My private note", "qwen3:8b").unwrap();

    let model = connect(&svc, &elsewhere(&fake));
    let error = send(&svc, Some(&chat), "Continue", &model).unwrap_err();
    assert!(error.contains("(historyChoice "), "{error}");
    assert!(fake.bodies(CHAT).is_empty(), "nothing was sent");

    let model = connect(&svc, &here(&fake));
    let (_, message) = send(&svc, Some(&chat), "Continue", &model).unwrap();
    assert_eq!(message["content"], "Hello");
    assert!(fake.bodies(CHAT)[0].to_string().contains("My private note"));
}

#[test]
fn a_server_that_wants_a_key_says_so_in_the_list_and_in_the_chat() {
    let local = ollama();
    let fake = FakeOllama::start(|req, s| match req.path.as_str() {
        // As vLLM and others do: the list is open, the chat is not.
        "/v1/models" => json_reply(s, 200, &json!({"data": [{"id": MODEL}]})),
        _ => json_reply(s, 401, &json!({"error": {"message": "Invalid API Key"}})),
    });
    let data = TempDir::new();
    let svc = service(&local, &data);
    let model = connect(&svc, &here(&fake));
    let error = match send(&svc, None, "Hi", &model) {
        Ok((_, message)) => message.to_string(),
        Err(error) => error,
    };
    assert!(
        error.contains("needs a key, which is not supported yet"),
        "{error}"
    );

    let locked = FakeOllama::start(|_, s| {
        json_reply(s, 401, &json!({"error": {"message": "Invalid API Key"}}))
    });
    remote_ollama::save_server(
        &svc.settings,
        &json!({"address": here(&locked)}),
        |_| unreachable!(),
    )
    .unwrap();
    let catalog = remote_ollama::catalog(
        &svc.settings,
        &svc.settings.get().unwrap(),
        &OllamaClient::new(local.addr).unwrap(),
    );
    assert!(
        catalog
            .server_error
            .as_deref()
            .unwrap()
            .contains("needs a key"),
        "{:?}",
        catalog.server_error
    );
    assert_eq!(catalog.models.len(), 1, "Ollama's own model is still there");
    assert!(catalog.reachable && catalog.error.is_none() && catalog.remote_error.is_none());
}

/// Adding a server changes nothing about what Ollama is sent.
#[test]
fn ollamas_request_body_is_the_same_with_a_server_connected() {
    let body = |connected: bool| {
        let local = ollama();
        let data = TempDir::new();
        let svc = service(&local, &data);
        if connected {
            connect(&svc, &here(&server(llama_props(), |_| Vec::new())));
        }
        let (_, message) = send(&svc, None, "Hi", "qwen3:8b").unwrap();
        assert!(message["request"].get("api").is_none());
        assert!(
            message["request"]["rounds"][0]
                .get("cachedTokens")
                .is_none()
        );
        local.chat_bodies().remove(0)
    };
    let plain = body(false);
    assert_eq!(plain, body(true));
    assert_eq!(
        plain,
        json!({"model": "qwen3:8b", "messages": [{"role": "user", "content": "Hi"}],
               "stream": true, "truncate": false}),
        "and is what it was before this kind of connection existed"
    );
}

/// The Models page offers Local AI (and no downloads) by `localReachable`, so a server that
/// answers must not hide that Ollama is off.
#[test]
fn with_the_server_up_ollama_being_off_is_still_said() {
    let local = ollama();
    let data = TempDir::new();
    let svc = service(&local, &data);
    connect(&svc, &here(&server(llama_props(), |_| Vec::new())));
    let installed = |addr| {
        crate::models::service::ModelLibrary::new(
            OllamaClient::new(addr).unwrap(),
            data.0.join("model-tests.json"),
        )
        .with_settings(Arc::clone(&svc.settings))
        .installed()
        .unwrap()
    };
    let on = installed(local.addr);
    assert_eq!(
        (&on["reachable"], &on["localReachable"]),
        (&json!(true), &json!(true))
    );
    let off = installed("127.0.0.1:9".parse().unwrap());
    assert_eq!(
        (&off["reachable"], &off["localReachable"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(off["models"].as_array().unwrap().len(), 1, "the server's");
}

/// The Models page and Settings: a server's model is never managed as Ollama's.
#[test]
fn a_servers_model_cannot_be_unloaded_deleted_tested_or_fitted() {
    let local = ollama();
    let fake = server(llama_props(), |_| Vec::new());
    let data = TempDir::new();
    let svc = service(&local, &data);
    let model = connect(&svc, &here(&fake));
    let client = OllamaClient::new(local.addr).unwrap();
    let settings =
        crate::settings::service::SettingsService::new(Arc::clone(&svc.settings), client.clone());
    let library = Arc::new(
        crate::models::service::ModelLibrary::new(client, data.0.join("model-tests.json"))
            .with_settings(Arc::clone(&svc.settings)),
    );
    let asked = |fake: &FakeOllama| fake.requests.lock().unwrap().len();
    let before = (asked(&local), asked(&fake));
    for error in [
        settings.unload(&model).unwrap_err(),
        library.delete(&model).unwrap_err(),
        library.test(&model, None, || {}).unwrap_err(),
    ] {
        assert!(
            error.contains("which Observatory doesn't manage"),
            "{error}"
        );
    }
    assert_eq!((asked(&local), asked(&fake)), before, "no server was asked");

    let rows = library.installed().unwrap();
    let row = rows["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == model)
        .unwrap()
        .clone();
    assert_eq!(row["server"], true);
    assert_eq!(row["remote"], false);
    assert_eq!(row["displayName"], "Sample-8B");
    assert_eq!(row["machine"], here(&fake));

    // Only the confirmed command writes the address, not an ordinary settings save.
    let sneaky = json!({"compatibleServer": {"address": "http://192.168.1.20:8080"}});
    assert!(settings.save(&sneaky).is_err());

    // Its details come from the server, never from Ollama's /api/show.
    let details = settings.model_details(&model).unwrap();
    assert_eq!(details["configuredContext"], 16384);
    assert_eq!(details["tools"], true);
    assert_eq!(details["thinking"], true);
    assert!(fake.bodies("/api/show").is_empty());
}
