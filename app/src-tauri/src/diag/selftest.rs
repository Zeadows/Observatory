//! The self-tests' environment and the end-to-end chat self-test (`OBSERVATORY_SELFTEST_CHAT=1`,
//! only together with `OBSERVATORY_SELFTEST_OUT`).
//!
//! Since S1b **both** self-tests (plain and chat) run in this environment: a temporary data
//! folder, a temporary WebView profile and the fake Ollama. No self-test reads or writes the
//! owner's data folder, takes its data lock or contacts the real Ollama.
//!
//! The real app, in its real WebView, sends a chat and shows the reply, without touching the
//! real Ollama or the owner's data:
//! - a fresh temporary folder holds the chats, settings, log and the WebView's own profile,
//!   and is deleted when the app exits;
//! - the chat and settings services talk to an in-process fake Ollama (the one the tests use,
//!   `diag/fake_ollama.rs`) on a free 127.0.0.1 port. There is no address setting anywhere else:
//!   this mode builds its own client, normal runs always use 127.0.0.1:11434.
//!
//! The page drives the turn through its real UI code (`js/selftest.js`) and reports what it
//! rendered; [`ChatSelfTest::verify`] then checks that against the files the app wrote.

use crate::diag::fake_ollama::{
    FakeOllama, chunk_line, done_line, end_chunks, json_reply, show_reply_with, stream_head,
    stream_lines, tool_call_line,
};
use crate::diag::selftest_preview::{self, Canary};
use crate::telemetry::bridge::PageReport;
use observatory_chats::{ChatStore, default_title};
use observatory_ollama::OllamaClient;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The one model the fake serves.
pub const MODEL: &str = "selftest:1b";
/// What the page types into the composer. It must never reach the log.
pub const PROMPT: &str = "Please say hello for the self-test";
/// The fake's reasoning, streamed before the answer.
pub const THINKING: &str = "The user wants a greeting, so I will greet them.";
/// The fake's answer: Markdown with a code block, streamed in pieces.
pub const ANSWER_PIECES: [&str; 3] = [
    "Hello from the **self-test**.\n\n",
    "```rust\nfn main() {}\n```\n\n",
    "That is all.",
];

/// The skill the fake model loads (with `load_skill`) before it answers.
pub const SKILL: &str = "code-review";

/// The fake's whole answer as it is stored.
pub fn answer() -> String {
    ANSWER_PIECES.concat()
}

fn start_fake() -> FakeOllama {
    FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/version" => json_reply(s, 200, &json!({ "version": "0.0.0-selftest" })),
        "/api/tags" => json_reply(
            s,
            200,
            &json!({ "models": [{
                "name": MODEL, "model": MODEL, "size": 1_000_000_000u64,
                "modified_at": "2026-01-01T00:00:00Z",
                "details": {"family": "qwen3", "parameter_size": "1B", "quantization_level": "Q4_K_M"},
            }] }),
        ),
        "/api/show" => json_reply(
            s,
            200,
            &show_reply_with(&["completion", "thinking", "tools"]),
        ),
        "/api/ps" => json_reply(s, 200, &json!({ "models": [] })),
        // First it loads a skill (the tool loop), then it answers.
        "/api/chat"
            if req.body.get("tools").is_some()
                && !req.body["messages"]
                    .as_array()
                    .is_some_and(|m| m.iter().any(|m| m["role"] == "tool")) =>
        {
            stream_lines(s, &[tool_call_line("load_skill", json!({ "name": SKILL }))]);
        }
        "/api/chat" => {
            let pause = || std::thread::sleep(Duration::from_millis(30));
            stream_head(s);
            let say = |s: &mut std::net::TcpStream, key: &str, text: &str| {
                let _ = chunk_line(s, json!({"message": {"role": "assistant", key: text}}));
            };
            say(s, "thinking", THINKING);
            for piece in ANSWER_PIECES {
                pause();
                say(s, "content", piece);
            }
            let _ = chunk_line(s, done_line());
            end_chunks(s);
        }
        _ => json_reply(s, 404, &json!({ "error": "not found" })),
    })
}

/// A new, unique folder name under the system temp folder, for one self-test run (not created).
pub fn scratch_root() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "observatory-selftest-{}-{nanos}",
        std::process::id()
    ))
}

/// A running self-test environment (plain or chat). Dropping it does not delete the folder: the
/// app does that at exit with [`remove_root`], because the process ends without running
/// destructors.
pub struct ChatSelfTest {
    pub root: PathBuf,
    pub data_dir: PathBuf,
    pub client: OllamaClient,
    /// Counts any network request a preview manages to make (see `diag/selftest_preview.rs`).
    pub canary: Canary,
    _fake: FakeOllama,
}

impl ChatSelfTest {
    /// Creates the temporary folder and starts the fake Ollama.
    pub fn start() -> Result<Self, String> {
        let root = scratch_root();
        let data_dir = crate::paths::selftest_data(&root);
        std::fs::create_dir_all(&data_dir)
            .map_err(|e| format!("could not create {}: {e}", data_dir.display()))?;
        let fake = start_fake();
        let client = OllamaClient::new(fake.addr).map_err(|e| e.message)?;
        Ok(Self {
            root,
            data_dir,
            client,
            canary: Canary::start()?,
            _fake: fake,
        })
    }

    /// The WebView's own profile folder, so the owner's cached page settings are not touched.
    pub fn webview_dir(&self) -> PathBuf {
        crate::paths::selftest_webview(&self.root)
    }

    /// The temporary data folder's layout.
    pub fn paths(&self) -> crate::paths::AppPaths {
        crate::paths::AppPaths::under(&self.data_dir)
    }

    /// Checks the page's report against what the app stored. Returns the problems found (none
    /// means success) and the log lines the run wrote.
    pub fn verify(&self, report: &PageReport) -> (Vec<String>, Vec<String>) {
        let mut problems = Vec::new();
        if let Some(error) = &report.chat_error {
            problems.push(format!("the page could not finish the chat: {error}"));
        }
        if report.chat_saved != Some(true) {
            problems.push("the page never showed the saved reply".to_owned());
        }
        let reply = report.chat_reply_text.as_deref().unwrap_or_default();
        for want in ["Hello from the self-test.", "fn main() {}", "That is all."] {
            if !reply.contains(want) {
                problems.push(format!("the rendered reply lacks {want:?}: {reply:?}"));
            }
        }
        let title = default_title(PROMPT);
        let titles = report.chat_list_titles.as_deref().unwrap_or_default();
        if !titles.contains(&title) {
            problems.push(format!(
                "the chat list does not show {title:?}, it shows {titles:?}"
            ));
        }
        if report.settings_rendered != Some(true) {
            problems.push("the Settings page did not render".to_owned());
        }
        for error in report.js_errors.as_deref().unwrap_or_default() {
            problems.push(format!("JavaScript error in the page: {error}"));
        }
        verify_request_body(report.request_body.as_ref(), &mut problems);
        selftest_preview::verify(report, &self.canary, &mut problems);
        self.verify_store(&mut problems);
        let log_lines = self.verify_log(&mut problems);
        (problems, log_lines)
    }

    fn verify_store(&self, problems: &mut Vec<String>) {
        let store = match ChatStore::open(&self.data_dir) {
            Ok(store) => store,
            Err(e) => return problems.push(format!("cannot open the temporary chat store: {e}")),
        };
        let list = store.list().unwrap_or_default();
        let [summary] = list.as_slice() else {
            return problems.push(format!(
                "expected exactly one chat in the temporary store, found {}",
                list.len()
            ));
        };
        let file = self.paths().chats.join(format!("{}.json", summary.id));
        if !file.is_file() {
            problems.push(format!("the chat file {} does not exist", file.display()));
        }
        let Ok(Some(chat)) = store.get(&summary.id) else {
            return problems.push("the stored chat cannot be read back".to_owned());
        };
        let roles: Vec<&str> = chat.messages().iter().map(|m| m.role()).collect();
        if roles != ["user", "assistant"] {
            return problems.push(format!("the stored chat has messages {roles:?}"));
        }
        let (user, assistant) = (&chat.messages()[0], &chat.messages()[1]);
        if user.content() != PROMPT {
            problems.push("the stored user message is not what the page typed".to_owned());
        }
        if assistant.content() != answer() {
            problems.push(format!(
                "the stored reply is {:?}, not the fake's answer",
                assistant.content()
            ));
        }
        if assistant.thinking() != THINKING {
            problems.push("the stored reply lacks the reasoning".to_owned());
        }
        if assistant.model() != MODEL || chat.model() != MODEL {
            problems.push("the stored chat does not name the self-test model".to_owned());
        }
        if assistant.error().is_some() || assistant.stopped() || assistant.stats().is_none() {
            problems.push("the stored reply is not a clean, finished one".to_owned());
        }
        // The tool loop: the skill the fake asked for, and the "What was sent" record.
        let reply =
            observatory_chats::JsonValue::Object(assistant.fields().clone()).to_serde_json();
        let skill = &reply["skills"][0];
        if skill["name"] != SKILL || skill["via"] != "tool" || skill["status"] != "loaded" {
            problems.push(format!(
                "the stored reply does not record the loaded skill: {skill}"
            ));
        }
        if !reply["skillCost"]["loaded"].as_u64().is_some_and(|n| n > 0) {
            problems.push("the stored reply has no skill cost".to_owned());
        }
        let request = &reply["request"];
        let rounds = request["rounds"].as_array().map_or(0, Vec::len);
        if rounds != 2 || request["rounds"][0]["toolsOffered"] != json!(["load_skill"]) {
            problems.push(format!(
                "the stored request record has {rounds} rounds, not 2"
            ));
        }
        if !request["system"]["text"]
            .as_str()
            .is_some_and(|t| t.contains("## Skill list"))
        {
            problems.push("the stored request record lacks the system prompt".to_owned());
        }
    }

    /// Checks the log and returns its lines.
    fn verify_log(&self, problems: &mut Vec<String>) -> Vec<String> {
        let path = self.paths().logs.join("observatory.log");
        let Ok(text) = std::fs::read_to_string(&path) else {
            problems.push(format!("no log file at {}", path.display()));
            return Vec::new();
        };
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let has = |needle: &str| lines.iter().any(|l| l.contains(needle));
        if !has("startup") {
            problems.push("the log has no startup line".to_owned());
        }
        if !has("chat turn:") || !has(&format!("model={MODEL} finish=Completed")) {
            problems.push("the log has no completed chat turn".to_owned());
        }
        selftest_preview::verify_log(&text, problems);
        for secret in [PROMPT, THINKING, "Hello from the self-test", "fn main"] {
            if text.contains(secret) {
                problems.push(format!("the log contains message text: {secret:?}"));
            }
        }
        lines
    }
}

/// "What was sent" › Copy request (JSON): the rebuilt body must be the JSON that went to the
/// fake Ollama (model and question) and must hold no long base64 run (images are placeholders).
fn verify_request_body(answer: Option<&serde_json::Value>, problems: &mut Vec<String>) {
    let Some(answer) = answer else {
        return problems.push("the page did not ask for the request body".to_owned());
    };
    if let Some(error) = answer.get("error") {
        return problems.push(format!("chat_request_body failed: {error}"));
    }
    let rounds = answer["rounds"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if rounds.is_empty() {
        return problems.push("the request body has no rounds".to_owned());
    }
    for round in rounds {
        let text = round["json"].as_str().unwrap_or_default();
        let Ok(body) = serde_json::from_str::<serde_json::Value>(text) else {
            return problems.push("a request body is not valid JSON".to_owned());
        };
        if body["model"] != MODEL {
            problems.push(format!("the request body names {:?}", body["model"]));
        }
        let asked = body["messages"].as_array().and_then(|m| {
            m.iter()
                .rev()
                .find(|x| x["role"] == "user")
                .and_then(|x| x["content"].as_str())
        });
        if asked != Some(PROMPT) {
            problems.push(format!("the request body's question is {asked:?}"));
        }
        if longest_base64_run(text) >= 200 {
            problems.push("the request body holds a long base64 run".to_owned());
        }
    }
}

/// The longest run of base64 characters (letters, digits, `+`, `/`, `=`) in `text`.
fn longest_base64_run(text: &str) -> usize {
    let mut best = 0;
    let mut run = 0;
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=') {
            run += 1;
            best = best.max(run);
        } else {
            run = 0;
        }
    }
    best
}

/// Deletes the temporary folder, retrying briefly because the WebView may still hold files.
pub fn remove_root(root: &Path) {
    for _ in 0..10 {
        if std::fs::remove_dir_all(root).is_ok() || !root.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    eprintln!("could not delete the self-test folder {}", root.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Self-test mode never touches the owner's data: the data folder and the WebView profile
    /// are new folders under the system temp folder, and the Ollama it talks to is the fake.
    #[test]
    fn the_self_test_environment_is_a_fresh_temporary_folder_with_the_fake_ollama() {
        let env = ChatSelfTest::start().unwrap();
        let temp = std::env::temp_dir();
        assert!(env.root.starts_with(&temp), "{}", env.root.display());
        assert!(env.data_dir.starts_with(&env.root));
        assert!(env.webview_dir().starts_with(&env.root));
        assert!(env.data_dir.is_dir());
        assert_eq!(
            std::fs::read_dir(&env.data_dir).unwrap().count(),
            0,
            "empty"
        );
        let name = env.root.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("observatory-selftest-"), "{name}");
        // The models it lists are the fake's, so it is not the real Ollama.
        let models = env.client.list_models().unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].name, MODEL);
        let other = ChatSelfTest::start().unwrap();
        assert_ne!(other.root, env.root, "every run has its own folder");
        remove_root(&env.root);
        remove_root(&other.root);
        assert!(!env.root.exists());
    }
}
