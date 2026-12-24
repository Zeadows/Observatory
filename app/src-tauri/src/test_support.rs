//! Shared by the service tests: the fake Ollama (see `diag/fake_ollama.rs`) and a temporary data
//! folder. Never talks to the real Ollama.

pub use crate::diag::fake_ollama::*;
use crate::permissions::confirm::Confirmation;
use crate::remote_ollama::{self, Config, Kind, TEST_COMPUTER};
use observatory_chats::{SettingsStore, now_iso};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// A fresh chat folder, removed when the test ends.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "observatory-chat-test-{}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed),
            now_iso().replace([':', '.'], "-")
        ));
        Self(dir)
    }

    /// A fresh folder under the workspace's `target/test-tmp`: Developer mode refuses the
    /// system temp folder (it is inside AppData), so file tool tests use this one.
    pub fn in_workspace() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp");
        let dir = std::path::absolute(base.join(format!(
            "dev-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed),
        )))
        .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // S9: `absolute` keeps `..` outside Windows; Developer mode stores a folder's real path,
        // so the tests use that spelling too.
        #[cfg(not(windows))]
        let dir = std::fs::canonicalize(&dir).unwrap();
        Self(dir)
    }
}

/// Review 2026-12-09 (03 F8, R10): with `OBSERVATORY_REQUIRE_SYMLINK_TESTS=1` (CI and the
/// release checklist) a link test that cannot make its link FAILS instead of skipping.
pub fn links_required() -> bool {
    std::env::var("OBSERVATORY_REQUIRE_SYMLINK_TESTS").is_ok_and(|v| v.trim() == "1")
}

/// Records a link test that could not run: a failure under [`links_required`], else a
/// visible "SKIPPED" line.
pub fn link_test_skipped(what: &str) {
    assert!(
        !links_required(),
        "{what}: the link could not be made, and OBSERVATORY_REQUIRE_SYMLINK_TESTS=1 forbids skipping"
    );
    eprintln!("SKIPPED: {what}: the link could not be made here");
}

/// A junction at `link` pointing to the folder `target`, made with `mklink /J` (no special
/// rights needed, unlike a symbolic link). False when it can't be made.
#[cfg(windows)]
pub fn junction(link: &std::path::Path, target: &std::path::Path) -> bool {
    std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .is_ok_and(|o| o.status.success())
}

/// S9: Linux has no junctions; the nearest thing, a symbolic link to the folder, stands in
/// (any user may make one).
#[cfg(unix)]
pub fn junction(link: &std::path::Path, target: &std::path::Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

/// Final review §6: with `OBSERVATORY_REQUIRE_JUNCTION_TESTS=1` (set by `scripts/check.ps1`
/// when it could make a junction here, which needs no special rights) a junction test that
/// can't make its junction FAILS instead of skipping, so a passing gate means every junction
/// assertion ran. [`links_required`] implies it.
pub fn junctions_required() -> bool {
    links_required()
        || std::env::var("OBSERVATORY_REQUIRE_JUNCTION_TESTS").is_ok_and(|v| v.trim() == "1")
}

/// [`junction`] that fails the test when it can't be made under [`junctions_required`].
pub fn junction_or_skip(link: &std::path::Path, target: &std::path::Path, what: &str) -> bool {
    let made = junction(link, target);
    if !made {
        assert!(
            !junctions_required(),
            "{what}: the junction could not be made, and OBSERVATORY_REQUIRE_JUNCTION_TESTS=1 forbids skipping"
        );
        link_test_skipped(what);
    }
    made
}

/// A file symbolic link (on Windows it needs Developer Mode or the symlink privilege). False, after
/// [`link_test_skipped`], when it can't be made.
pub fn file_symlink_or_skip(target: &std::path::Path, link: &std::path::Path, what: &str) -> bool {
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link);
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    match made {
        Ok(()) => true,
        Err(e) => {
            link_test_skipped(&format!("{what} ({e})"));
            false
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// F5: pauses at named points in the code under test, keyed by a folder so tests running in
/// parallel never meet. A hook runs once, on the thread that reaches the point.
pub mod pauses {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    type Hook = Box<dyn FnOnce() + Send>;
    static HOOKS: Mutex<Vec<(&'static str, PathBuf, Hook)>> = Mutex::new(Vec::new());

    pub fn set(point: &'static str, folder: &Path, hook: impl FnOnce() + Send + 'static) {
        HOOKS
            .lock()
            .unwrap()
            .push((point, folder.to_path_buf(), Box::new(hook)));
    }

    pub fn hit(point: &str, folder: &Path) {
        let hook = {
            let mut hooks = HOOKS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            hooks
                .iter()
                .position(|(p, f, _)| *p == point && f == folder)
                .map(|i| hooks.remove(i).2)
        };
        if let Some(hook) = hook {
            hook();
        }
    }
}

/// Runs a test for both kinds of connection to another computer: Ollama there, and your own
/// server there. The same consent rules must hold for each.
pub fn both_kinds(test: impl Fn(Kind)) {
    for kind in Kind::ALL {
        eprintln!("connection: {kind:?}");
        test(kind);
    }
}

/// Connects `fake` as another computer and returns its origin and its first model's id. For
/// your own server the same scripted fake is reached through [`openai_front`], so a test reads
/// the requests it received in one shape for both kinds.
pub fn connect_elsewhere(kind: Kind, store: &SettingsStore, fake: &FakeOllama) -> (String, String) {
    let (origin, settings) = match kind {
        Kind::Ollama => {
            let origin = format!("http://{}", fake.addr);
            let settings = remote_ollama::save(store, &json!({ "address": origin }), |_| {
                unreachable!("a home-network address needs no dialog")
            });
            (origin, settings)
        }
        Kind::Compatible => {
            let origin = format!("http://{TEST_COMPUTER}:{}", openai_front(fake.addr).port());
            let settings = remote_ollama::save_server(store, &json!({ "address": origin }), |_| {
                Confirmation::Confirmed
            });
            (origin, settings)
        }
    };
    let config = Config::of(kind, &settings.unwrap()).unwrap();
    let models = remote_ollama::remote_catalog(store, &config).unwrap();
    let model = models.iter().find(|m| !m.info.name.contains("embed"));
    let model = model.unwrap();
    assert!(model.remote && model.server == (kind == Kind::Compatible));
    (origin, model.id.clone())
}

/// Connects `fake` as your own server on this PC and returns its first model's id.
pub fn connect_own_server(store: &SettingsStore, fake: &FakeOllama) -> String {
    let address = json!({ "address": format!("http://{}", openai_front(fake.addr)) });
    let settings = remote_ollama::save_server(store, &address, |_| {
        unreachable!("a server on this PC needs no dialog")
    });
    let config = Config::of(Kind::Compatible, &settings.unwrap()).unwrap();
    let model = remote_ollama::remote_catalog(store, &config)
        .unwrap()
        .remove(0);
    assert!(!model.remote && model.server);
    model.id
}

/// Turns the connection off, as Settings does.
pub fn disconnect(kind: Kind, store: &SettingsStore) {
    let off = |_: &_| unreachable!("turning it off asks nothing");
    match kind {
        Kind::Ollama => remote_ollama::save(store, &Value::Null, off),
        Kind::Compatible => remote_ollama::save_server(store, &Value::Null, off),
    }
    .unwrap();
}

/// A llama-server look-alike in front of a scripted fake Ollama: it speaks the OpenAI chat API
/// and passes everything on. The same fake always gets the same front, so an address can be
/// turned off and on again.
fn openai_front(fake: SocketAddr) -> SocketAddr {
    static FRONTS: Mutex<Option<HashMap<SocketAddr, SocketAddr>>> = Mutex::new(None);
    let mut fronts = FRONTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *fronts
        .get_or_insert_default()
        .entry(fake)
        .or_insert_with(|| {
            FakeOllama::start(move |req, s| {
                let (path, query) = req.path.split_once('?').unwrap_or((&req.path, ""));
                match path {
                    "/v1/models" => {
                        let (_, tags) = ask(fake, "/api/tags", &Value::Null);
                        let data: Vec<Value> = tags["models"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|m| json!({"id": m["name"]}))
                            .collect();
                        json_reply(s, 200, &json!({ "data": data }));
                    }
                    "/props" => {
                        assert!(query.contains("autoload=false"));
                        let (_, show) = ask(fake, "/api/show", &json!({}));
                        let can = |what: &str| {
                            show["capabilities"]
                                .as_array()
                                .is_some_and(|c| c.iter().any(|c| c == what))
                        };
                        let thinking = if can("thinking") {
                            "enable_thinking"
                        } else {
                            ""
                        };
                        json_reply(
                            s,
                            200,
                            &json!({
                                "build_info": "b1-test",
                                "default_generation_settings": {"n_ctx": 8192},
                                "chat_template": thinking,
                                "chat_template_caps": {"supports_tools": can("tools")},
                                "modalities": {"vision": can("vision")},
                            }),
                        );
                    }
                    "/v1/chat/completions" => pass_on(fake, &req.body, s),
                    _ => json_reply(s, 404, &json!({"error": {"message": "not found"}})),
                }
            })
            .addr
        })
}

/// One request to the fake: its status, and a reader at the start of the body.
fn request(fake: SocketAddr, path: &str, body: &Value) -> (u16, BufReader<TcpStream>) {
    let mut s = TcpStream::connect(fake).unwrap();
    let method = if body.is_null() { "GET" } else { "POST" };
    let body = body.to_string();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut reader = BufReader::new(s);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let status = line.split(' ').nth(1).unwrap().parse().unwrap();
    while line != "\r\n" {
        line.clear();
        assert!(reader.read_line(&mut line).unwrap() > 0);
    }
    (status, reader)
}

fn ask(fake: SocketAddr, path: &str, body: &Value) -> (u16, Value) {
    let (status, mut reader) = request(fake, path, body);
    let mut text = String::new();
    reader.read_to_string(&mut text).unwrap();
    (status, serde_json::from_str(&text).unwrap())
}

/// Sends an OpenAI chat request to the fake as Ollama's, and its reply back as it arrives.
fn pass_on(fake: SocketAddr, body: &Value, s: &mut TcpStream) {
    let (status, mut reader) = request(fake, "/api/chat", &as_ollama(body));
    if status != 200 {
        let mut text = String::new();
        reader.read_to_string(&mut text).unwrap();
        let error: Value = serde_json::from_str(&text).unwrap();
        json_reply(s, status, &json!({"error": {"message": error["error"]}}));
        return;
    }
    let _ = s.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    );
    let mut calls = 0;
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        // The lines between are the sizes of the chunks.
        if let Ok(v @ Value::Object(_)) = serde_json::from_str::<Value>(line.trim()) {
            let event = if v["done"] == true {
                let reason = if calls > 0 { "tool_calls" } else { "stop" };
                json!({
                    "choices": [{"delta": {}, "finish_reason": reason}],
                    "usage": {"prompt_tokens": v["prompt_eval_count"], "completion_tokens": v["eval_count"]},
                })
            } else {
                let message = &v["message"];
                let tool_calls: Vec<Value> = message["tool_calls"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|call| {
                        let f = &call["function"];
                        calls += 1;
                        json!({"index": calls - 1, "id": format!("call-{calls}"), "function":
                            {"name": f["name"], "arguments": f["arguments"].to_string()}})
                    })
                    .collect();
                json!({"choices": [{"delta": {
                    "content": message["content"],
                    "reasoning_content": message["thinking"],
                    "tool_calls": tool_calls,
                }}]})
            };
            if write!(s, "data: {event}\n\n").is_err() {
                return;
            }
        }
        line.clear();
    }
    let _ = s.write_all(b"data: [DONE]\n\n");
}

/// The request's messages as Ollama has them: images on their own, arguments as objects.
fn as_ollama(body: &Value) -> Value {
    let mut out = body.clone();
    for m in out["messages"].as_array_mut().unwrap() {
        if let Some(parts) = m["content"].as_array().cloned() {
            let texts = parts.iter().filter_map(|p| p["text"].as_str());
            m["content"] = json!(texts.collect::<String>());
            let images = parts
                .iter()
                .filter_map(|p| p["image_url"]["url"].as_str()?.split_once(";base64,"));
            m["images"] = images.map(|(_, data)| json!(data)).collect();
        }
        for call in m["tool_calls"].as_array_mut().into_iter().flatten() {
            let arguments = call["function"]["arguments"].as_str().unwrap();
            call["function"]["arguments"] = serde_json::from_str(arguments).unwrap();
        }
    }
    out
}
