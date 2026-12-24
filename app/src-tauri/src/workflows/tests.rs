//! Workflows against a stand-in for Ollama. Nothing here reaches a real model or the network.

mod boxes_tests;
mod engine_tests;
mod graph_tests;
mod safety_tests;
mod store_tests;
mod templates_tests;

use super::model::Workflow;
use super::run::Env;
use super::service::{Start, WorkflowService};
use super::store::PickKind;
use crate::chat::service::ChatService;
use crate::data::picker::{FolderPicker, Purpose};
use crate::test_support::{FakeOllama, TempDir, json_reply, show_reply, stream_lines};
use observatory_chats::{ChatStore, SettingsStore};
use observatory_ollama::{OllamaClient, RetryPolicy, StreamConfig};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the stand-in answers: the first choice, a value for each field, or a fixed sentence with
/// the number of requests so far.
fn answer(body: &Value, n: usize) -> String {
    let properties = &body["format"]["properties"];
    if let Some(kinds) = properties["kind"]["enum"].as_array() {
        return json!({ "kind": kinds[0] }).to_string();
    }
    if let Some(properties) = properties.as_object() {
        let filled: serde_json::Map<String, Value> = properties
            .iter()
            .map(|(name, p)| {
                let v = match p["type"].as_str() {
                    Some("number") => json!(12.5),
                    Some("boolean") => json!(true),
                    Some("array") => json!(["a", "b"]),
                    _ => json!(format!("the {name}")),
                };
                (name.clone(), v)
            })
            .collect();
        return Value::Object(filled).to_string();
    }
    format!("Answer {n}.")
}

/// The parts of Ollama that are the same in every test.
pub fn basics(path: &str, body: &Value, s: &mut std::net::TcpStream) {
    match path {
        "/api/tags" => json_reply(
            s,
            200,
            &json!({"models": [{"name": "small:1b"}, {"name": "nomic-embed-text:latest", "digest": "d"}]}),
        ),
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/embed" => {
            let n = body["input"].as_array().map_or(1, Vec::len);
            json_reply(s, 200, &json!({"embeddings": vec![vec![1.0, 0.0]; n]}));
        }
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    }
}

pub fn says(s: &mut std::net::TcpStream, text: &str) {
    stream_lines(
        s,
        &[json!({"message": {"role": "assistant", "content": text}})],
    );
}

pub fn ollama() -> FakeOllama {
    let count = Mutex::new(0);
    FakeOllama::start(move |req, s| {
        if req.path == "/api/chat" {
            let n = {
                let mut n = count.lock().unwrap();
                *n += 1;
                *n
            };
            says(s, &answer(&req.body, n));
        } else {
            basics(&req.path, &req.body, s);
        }
    })
}

/// A system dialog that answers from a list.
#[derive(Default)]
pub struct Dialog(Mutex<VecDeque<PathBuf>>);

impl Dialog {
    pub fn next(&self, path: impl Into<PathBuf>) {
        self.0.lock().unwrap().push_back(path.into());
    }

    fn take(&self) -> Option<PathBuf> {
        self.0.lock().unwrap().pop_front()
    }
}

impl FolderPicker for Dialog {
    fn pick(&self, _: Purpose, _: &str, _: Option<&Path>) -> Option<PathBuf> {
        self.take()
    }
    fn pick_file(&self, _: &str, _: &[&str], _: Option<&Path>) -> Option<PathBuf> {
        self.take()
    }
    fn pick_files(&self, _: &str) -> Vec<PathBuf> {
        self.take().into_iter().collect()
    }
    fn pick_save(&self, _: &str, _: &str) -> Option<PathBuf> {
        self.take()
    }
}

pub struct Case {
    pub svc: Arc<WorkflowService>,
    pub chat: Arc<ChatService>,
    pub settings: Arc<SettingsStore>,
    pub fake: FakeOllama,
    pub dialog: Arc<Dialog>,
    pub events: Arc<Mutex<Vec<Value>>>,
    pub data: TempDir,
    /// A folder a box may read and write.
    pub mine: TempDir,
}

pub fn case() -> Case {
    with(ollama())
}

pub fn with(fake: FakeOllama) -> Case {
    let data = TempDir::in_workspace();
    let mine = TempDir::in_workspace();
    let settings = Arc::new(SettingsStore::open(&data.0).unwrap());
    settings
        .update(|s| s.set("model", json!("small:1b")))
        .unwrap();
    let client = OllamaClient::new(fake.addr).unwrap();
    let stream = StreamConfig {
        first_byte_timeout: Duration::from_secs(5),
        stall_timeout: Duration::from_secs(10),
        retry: RetryPolicy {
            max_attempts: 1,
            initial_delay: Duration::from_millis(10),
            multiplier: 1.0,
            max_delay: Duration::from_millis(10),
        },
        max_line_bytes: 1024 * 1024,
    };
    let dialog = Arc::new(Dialog::default());
    let chat = Arc::new(
        ChatService::new(
            ChatStore::open(&data.0).unwrap(),
            Arc::clone(&settings),
            client.clone(),
            stream.clone(),
        )
        .with_picker(Arc::clone(&dialog) as Arc<dyn FolderPicker>, Arc::default()),
    );
    let svc = Arc::new(WorkflowService::new(
        data.0.join("workflows"),
        data.0.join("workflow-reviews.json"),
        Env {
            settings: Arc::clone(&settings),
            client,
            game: Arc::clone(&chat.game),
            knowledge: chat.knowledge(),
            chat: Arc::clone(&chat),
            stream,
        },
    ));
    svc.set_picker(Arc::clone(&dialog) as Arc<dyn FolderPicker>);
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let seen = Arc::clone(&events);
    svc.set_emit(Arc::new(move |e| seen.lock().unwrap().push(e)));
    Case {
        svc,
        chat,
        settings,
        fake,
        dialog,
        events,
        data,
        mine,
    }
}

pub fn node(id: &str, kind: &str, settings: Value) -> Value {
    json!({ "id": id, "type": kind, "settings": settings })
}

pub fn text(id: &str, text: &str) -> Value {
    node(id, "text", json!({ "text": text }))
}

/// A Show box called `out`.
pub fn out() -> Value {
    node("out", "show", json!({}))
}

/// A workflow from boxes and wires written as `a.text>b.slot.name`.
pub fn doc(boxes: &[Value], wires: &[&str]) -> Value {
    let end = |s: &str| {
        let (id, socket) = s.split_once('.').unwrap();
        json!([id, socket])
    };
    let wires: Vec<Value> = wires
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let (from, to) = w.split_once('>').unwrap();
            json!({ "id": format!("w{i}"), "from": end(from), "to": end(to) })
        })
        .collect();
    // Left to right as they are written.
    let boxes: Vec<Value> = boxes
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let mut b = b.clone();
            b["x"] = json!(i as f64 * 300.0);
            b
        })
        .collect();
    json!({
        "format": "observatory-workflow", "version": 1, "name": "Test",
        "boxes": boxes, "wires": wires,
    })
}

pub fn flow(boxes: &[Value], wires: &[&str]) -> Workflow {
    Workflow::from_value(doc(boxes, wires)).unwrap()
}

impl Case {
    /// Saves a workflow made here and returns its id.
    pub fn add(&self, boxes: &[Value], wires: &[&str]) -> String {
        self.svc.store().add(flow(boxes, wires)).unwrap().id
    }

    pub fn change(&self, id: &str, boxes: &[Value], wires: &[&str]) {
        let mut d = doc(boxes, wires);
        d["id"] = json!(id);
        self.svc.save(d).unwrap();
    }

    /// A choice made in the dialog, as a setting holds it.
    pub fn pick(&self, kind: PickKind, path: impl Into<PathBuf>) -> Value {
        self.dialog.next(path);
        let picked = self.svc.pick(kind, "").unwrap();
        json!({ "pick": picked["id"] })
    }

    /// Starts a run, saying yes to what it asks first.
    pub fn start_with(&self, start: Start) -> Value {
        let first = self.svc.start(start.clone()).unwrap();
        let Some(abilities) = first["review"]["abilities"].as_array() else {
            return first;
        };
        let agreed = abilities
            .iter()
            .map(|a| a["key"].as_str().unwrap().to_owned())
            .collect();
        self.svc
            .start(Start {
                agreed: Some(agreed),
                ..start
            })
            .unwrap()
    }

    pub fn start(&self, id: &str) {
        self.go(Start {
            id: id.to_owned(),
            ..Start::default()
        });
    }

    pub fn go(&self, start: Start) {
        let started = self.start_with(start);
        assert!(started["run"].is_string(), "{started:#}");
    }

    pub fn finish(&self) -> Value {
        let until = Instant::now() + Duration::from_secs(20);
        while self.svc.is_busy() {
            assert!(Instant::now() < until, "the run did not end");
            std::thread::sleep(Duration::from_millis(5));
        }
        self.svc.status()
    }

    /// Runs to the end.
    pub fn run(&self, id: &str) -> Value {
        self.start(id);
        self.finish()
    }

    pub fn run_fine(&self, id: &str) -> Value {
        let done = self.run(id);
        assert_eq!(done["outcome"], "done", "{done:#}");
        done
    }

    /// Runs boxes that end in [`out`] and returns what it shows.
    pub fn shows(&self, boxes: &[Value], wires: &[&str]) -> String {
        let id = self.add(boxes, wires);
        let done = self.run_fine(&id);
        shown(&done, "out")
    }

    /// Runs and returns why it failed.
    pub fn fails(&self, boxes: &[Value], wires: &[&str]) -> String {
        let id = self.add(boxes, wires);
        let done = self.run(&id);
        assert_eq!(done["outcome"], "failed", "{done:#}");
        done["error"].as_str().unwrap().to_owned()
    }

    /// What stands in the way of running, as `box: message`.
    pub fn problems(&self, id: &str) -> Vec<String> {
        let got = self
            .svc
            .start(Start {
                id: id.to_owned(),
                ..Start::default()
            })
            .unwrap();
        got["problems"]
            .as_array()
            .unwrap_or_else(|| panic!("{got:#}"))
            .iter()
            .map(|p| {
                format!(
                    "{}: {}",
                    p["box"].as_str().unwrap_or("-"),
                    p["message"].as_str().unwrap()
                )
            })
            .collect()
    }

    pub fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.mine.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    /// Waits for a question and returns it.
    pub fn question(&self) -> Value {
        self.until("a question", |s| s["ask"].is_object())["ask"].clone()
    }

    pub fn until(&self, what: &str, is: impl Fn(&Value) -> bool) -> Value {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let status = self.svc.status();
            if is(&status) {
                return status;
            }
            assert!(Instant::now() < until, "waited for {what}: {status:#}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Points "Ollama on another computer" at `fake` and returns the id of its model.
    pub fn use_remote(&self, fake: &FakeOllama) -> String {
        let settings = crate::remote_ollama::save(
            &self.settings,
            &json!({"address": format!("http://{}", fake.addr)}),
            |_| unreachable!("a home-network address needs no dialog"),
        )
        .unwrap();
        let config = crate::remote_ollama::Config::read(&settings).unwrap();
        crate::remote_ollama::remote_catalog(&self.settings, &config)
            .unwrap()
            .into_iter()
            .find(|m| m.id.contains("small"))
            .unwrap()
            .id
    }

    /// A knowledge collection over the folder [`Self::mine`].
    pub fn collection(&self, name: &str) -> String {
        let knowledge = self.chat.knowledge();
        let id = knowledge.create(name).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        self.dialog.next(self.mine.0.clone());
        knowledge
            .add(
                &id,
                crate::knowledge::store::SourceKind::Folder,
                &mut |_| {},
            )
            .unwrap();
        id
    }
}

pub fn shown(status: &Value, id: &str) -> String {
    status["boxes"][id]["shown"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

pub fn state<'a>(status: &'a Value, id: &str) -> &'a str {
    status["boxes"][id]["state"].as_str().unwrap_or("-")
}

/// The run's log as text.
pub fn log(status: &Value) -> String {
    status["log"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["text"].as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn asked(fake: &FakeOllama) -> usize {
    fake.chat_bodies().len()
}
