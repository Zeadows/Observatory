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
    FakeOllama, chunk_line, done_line_for, end_chunks, json_reply, overflow_reply,
    prompt_tokens_of, show_reply_with, stream_head, tool_call_line,
};
use crate::diag::selftest_context;
use crate::diag::selftest_history;
use crate::diag::selftest_preview::{self, Canary};
use crate::telemetry::bridge::PageReport;
use observatory_chats::{ChatStore, default_title};
use observatory_ollama::OllamaClient;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The one model the fake serves.
pub const MODEL: &str = "selftest:1b";
/// S8a: the model the setup step downloads through the fake (`js/selftest-setup.js`).
pub const SETUP_PULL: &str = "selftest/tiny:1b";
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

// ---- S5: retries, context overflow and compaction (see `js/selftest-context.js`) ----------

/// A question the fake first answers with "503 busy" (once), so the app retries it visibly.
pub const RETRY_PROMPT: &str = "Self-test: Ollama is busy at first";
/// The start of a message far too long for the fake model's context (8,192 tokens).
pub const OVERFLOW_PROMPT: &str = "Self-test: this message is too long for the model. ";
/// How long the overflow message is (characters): about 11,000 tokens at 4 characters each.
pub const OVERFLOW_CHARS: usize = 44_000;
/// Asked after the summary was saved, so its request carries the summary.
pub const FOLLOWUP_PROMPT: &str = "Self-test: a question after the summary";
/// What the fake writes when asked for a summary.
pub const SUMMARY_TEXT: &str = "- The self-test asked a question while Ollama was busy.";
/// The fake model's context (`num_ctx 8192` in `show_reply_with`).
pub const FAKE_CONTEXT: u64 = 8192;

/// The question a request ends with (the last user message), if any. Messages Observatory adds
/// itself (H5's workspace context after the question, notes between steps) start with
/// "[Observatory]" and are not the question.
fn last_question(body: &Value) -> Option<&str> {
    body["messages"]
        .as_array()?
        .iter()
        .rev()
        .filter(|m| m["role"] == "user")
        .filter_map(|m| m["content"].as_str())
        .find(|text| !text.starts_with("[Observatory]"))
}

/// Streams `lines` and a final line whose prompt count matches the body (as a real model would
/// count it, so the app's truncation check sees believable numbers).
fn stream_for(s: &mut std::net::TcpStream, body: &Value, lines: &[Value]) {
    stream_head(s);
    for line in lines {
        if chunk_line(s, line.clone()).is_err() {
            return;
        }
    }
    let _ = chunk_line(s, done_line_for(body));
    end_chunks(s);
}

/// The file the fake model reads (with `read_file`) in the chat self-test's workspace folder.
pub const NOTE_FILE: &str = "notes.txt";
/// Its text. Like the prompt, it must never reach the log.
pub const NOTE_TEXT: &str = "Self-test workspace note: the lookup reached the file.";
/// The workspace folder's name prefix; [`remove_root`] deletes only a folder named like this.
const WORKSPACE_PREFIX: &str = "observatory-selftest-ws-";
/// Inside the temporary root: the path of the workspace folder (it can't live under the temp
/// folder, because AppData can never be an allowed folder).
const WORKSPACE_NOTE: &str = "workspace.txt";

/// How many tool results a chat request carries.
fn tool_results(body: &serde_json::Value) -> usize {
    body["messages"]
        .as_array()
        .map_or(0, |m| m.iter().filter(|m| m["role"] == "tool").count())
}

/// Whether a chat request offers the tool `name`.
fn offers(body: &serde_json::Value, name: &str) -> bool {
    body["tools"]
        .as_array()
        .is_some_and(|t| t.iter().any(|t| t["function"]["name"] == name))
}

/// A new workspace folder for the chat self-test, beside the executable (outside AppData and
/// the temp folder, so the folder rules accept it), holding [`NOTE_FILE`].
fn make_workspace(root: &Path) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("no executable path: {e}"))?;
    let parent = exe.parent().ok_or("the executable has no folder")?;
    let name = root
        .file_name()
        .map(|n| {
            n.to_string_lossy()
                .replace("observatory-selftest-", WORKSPACE_PREFIX)
        })
        .ok_or("the self-test folder has no name")?;
    let ws = parent.join(name);
    std::fs::create_dir_all(&ws).map_err(|e| format!("could not create {}: {e}", ws.display()))?;
    std::fs::write(ws.join(NOTE_FILE), NOTE_TEXT)
        .map_err(|e| format!("could not write the workspace note: {e}"))?;
    std::fs::write(root.join(WORKSPACE_NOTE), ws.to_string_lossy().as_bytes())
        .map_err(|e| format!("could not record the workspace: {e}"))?;
    Ok(ws)
}

fn start_fake() -> FakeOllama {
    let busy_sent = AtomicBool::new(false);
    FakeOllama::start(move |req, s| match req.path.as_str() {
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
        // S5: a request that does not fit is refused exactly as Ollama 0.40.21 does with
        // `truncate: false` (D14): HTTP 400 with the counts, never a silent cut.
        "/api/chat"
            if req.body["truncate"] == false && prompt_tokens_of(&req.body) > FAKE_CONTEXT =>
        {
            overflow_reply(s, prompt_tokens_of(&req.body), FAKE_CONTEXT);
        }
        // S5: busy once for the retry question, before anything is streamed.
        "/api/chat"
            if last_question(&req.body) == Some(RETRY_PROMPT)
                && !busy_sent.swap(true, Ordering::SeqCst) =>
        {
            json_reply(s, 503, &json!({ "error": "server busy, please try again" }));
        }
        // S5: "Summarise older messages…" sends the summary instructions as the system prompt.
        "/api/chat"
            if req.body["messages"][0]["content"] == crate::chat::context::SUMMARY_INSTRUCTIONS =>
        {
            stream_for(
                s,
                &req.body,
                &[json!({"message": {"role": "assistant", "content": SUMMARY_TEXT}})],
            );
        }
        // First it loads a skill (the tool loop); when the file tools are offered (the chat
        // self-test's Coding profile) it then reads the workspace note; then it answers.
        "/api/chat" if req.body.get("tools").is_some() && tool_results(&req.body) == 0 => {
            stream_for(
                s,
                &req.body,
                &[tool_call_line("load_skill", json!({ "name": SKILL }))],
            );
        }
        "/api/chat" if tool_results(&req.body) == 1 && offers(&req.body, "read_file") => {
            stream_for(
                s,
                &req.body,
                &[tool_call_line("read_file", json!({ "path": NOTE_FILE }))],
            );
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
            let _ = chunk_line(s, done_line_for(&req.body));
            end_chunks(s);
        }
        // S8a: a download, as Ollama streams it: the manifest, progress, then success.
        "/api/pull" => {
            stream_head(s);
            let _ = chunk_line(s, json!({"status": "pulling manifest"}));
            let digest = format!("sha256:{}", "5".repeat(64));
            for done in [0u64, 300_000_000, 700_000_000, 1_000_000_000] {
                std::thread::sleep(Duration::from_millis(250));
                let _ = chunk_line(
                    s,
                    json!({"status": "pulling 555555555555", "digest": digest, "total": 1_000_000_000u64, "completed": done}),
                );
            }
            let _ = chunk_line(s, json!({"status": "verifying sha256 digest"}));
            let _ = chunk_line(s, json!({"status": "success"}));
            end_chunks(s);
        }
        _ => json_reply(s, 404, &json!({ "error": "not found" })),
    })
}

fn start_side_remote() -> FakeOllama {
    FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/tags" => json_reply(s, 200, &json!({"models": [{"name": MODEL}]})),
        "/api/show" => json_reply(s, 200, &show_reply_with(&["completion"])),
        "/api/ps" => json_reply(s, 200, &json!({"models": []})),
        "/api/chat" => stream_for(
            s,
            &req.body,
            &[
                json!({"message": {"role": "assistant", "content": "Reply from the other computer."}}),
            ],
        ),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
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
    /// The chat self-test's allowed workspace folder (deleted with the root by [`remove_root`]).
    pub workspace: Option<PathBuf>,
    pub client: OllamaClient,
    /// Counts any network request a preview manages to make (see `diag/selftest_preview.rs`).
    pub canary: Canary,
    _fake: FakeOllama,
    side_remote: Option<FakeOllama>,
}

impl ChatSelfTest {
    /// Creates the temporary folder and starts the fake Ollama. The chat self-test (`chat`) also
    /// gets a workspace folder and settings of an existing Developer-mode owner (`mode`
    /// developer plus that folder), so its lookup goes through the permission engine end to end
    /// via the old-settings mapping (Coding profile, Read in the workspace).
    pub fn start(chat: bool) -> Result<Self, String> {
        let root = scratch_root();
        let data_dir = crate::paths::selftest_data(&root);
        std::fs::create_dir_all(&data_dir)
            .map_err(|e| format!("could not create {}: {e}", data_dir.display()))?;
        let side_remote = chat.then(start_side_remote);
        let workspace = if let Some(remote) = &side_remote {
            let ws = make_workspace(&root)?;
            let allowed = crate::dev::policy::check_folder_to_allow(&ws.to_string_lossy())
                .map_err(|e| format!("the self-test workspace is refused: {e}"))?;
            let settings = json!({
                "model": MODEL, "mode": "developer", "allowedFolders": [allowed],
                "remoteOllama": { "address": format!("http://{}", remote.addr), "only": false },
            });
            std::fs::write(
                crate::paths::AppPaths::under(&data_dir).settings,
                settings.to_string(),
            )
            .map_err(|e| format!("could not write the self-test settings: {e}"))?;
            // S6a: a long chat and many more chats, for the history steps.
            selftest_history::seed(&data_dir)
                .map_err(|e| format!("could not write the self-test chats: {e}"))?;
            Some(PathBuf::from(allowed))
        } else {
            None
        };
        let fake = start_fake();
        let client = OllamaClient::new(fake.addr).map_err(|e| e.message)?;
        Ok(Self {
            root,
            data_dir,
            workspace,
            client,
            canary: Canary::start()?,
            _fake: fake,
            side_remote,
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
        self.verify_setup(report, &mut problems);
        verify_richtext(report.richtext.as_ref(), &mut problems);
        selftest_preview::verify(report, &self.canary, &mut problems);
        if let Some(remote) = &self.side_remote {
            selftest_preview::verify_side_remote(remote, &mut problems);
        }
        self.verify_store(report, &mut problems);
        let log_lines = self.verify_log(&mut problems);
        (problems, log_lines)
    }

    /// S8a: the setup step (`js/selftest-setup.js`): the system check showed Ollama running,
    /// the Local AI control said so, and the download went to the fake as one `/api/pull` of
    /// [`SETUP_PULL`] whose progress the page showed, in the setup and in the top bar.
    fn verify_setup(&self, report: &PageReport, problems: &mut Vec<String>) {
        let Some(setup) = report.setup.as_ref() else {
            return problems.push("the page did not report the setup step".to_owned());
        };
        if let Some(error) = setup.get("error").and_then(Value::as_str) {
            problems.push(format!("the setup step failed: {error}"));
        }
        let running = setup["rows"]["running"].as_str().unwrap_or_default();
        if !running.starts_with("Yes, version 0.0.0-selftest") {
            problems.push(format!("the system check's Ollama row says {running:?}"));
        }
        let control = setup["localAi"].as_str().unwrap_or_default();
        if control != "Running" {
            problems.push(format!("the status chip says {control:?}"));
        }
        if setup["progressSeen"] != true || setup["pulled"] != true {
            problems.push(format!("the download was not shown to the end: {setup}"));
        }
        if setup["indicatorSeen"] != true {
            problems.push(format!(
                "the top bar's download line (with Cancel) was not shown: {setup}"
            ));
        }
        let pulls: Vec<Value> = self
            ._fake
            .requests
            .lock()
            .map(|r| {
                r.iter()
                    .filter(|(p, _)| p == "/api/pull")
                    .map(|(_, b)| b.clone())
                    .collect()
            })
            .unwrap_or_default();
        if pulls.len() != 1 || pulls[0]["model"] != SETUP_PULL || pulls[0]["stream"] != true {
            problems.push(format!(
                "the fake Ollama got these downloads, not one of {SETUP_PULL}: {pulls:?}"
            ));
        }
    }

    fn verify_store(&self, report: &PageReport, problems: &mut Vec<String>) {
        let store = match ChatStore::open(&self.data_dir) {
            Ok(store) => store,
            Err(e) => return problems.push(format!("cannot open the temporary chat store: {e}")),
        };
        // S5: the retry, overflow and compaction steps make two more chats.
        selftest_context::verify(report, &store, problems);
        // S6a: the long chat (edited and regenerated in the page) and the filler chats.
        selftest_history::verify(report, &store, problems);
        let list = store.list().unwrap_or_default();
        if list.len() != selftest_history::chats() {
            problems.push(format!(
                "expected {} chats in the temporary store, found {}",
                selftest_history::chats(),
                list.len()
            ));
        }
        let title = default_title(PROMPT);
        let Some(summary) = list.iter().find(|s| s.title == title) else {
            return problems.push("the main self-test chat is not in the store".to_owned());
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
        let offered = &request["rounds"][0]["toolsOffered"];
        let offers = |t: &str| offered.as_array().is_some_and(|a| a.iter().any(|x| x == t));
        if rounds != 3 || !offers("load_skill") || !offers("read_file") {
            problems.push(format!(
                "the stored request record has {rounds} rounds, not 3, offering {offered}"
            ));
        }
        self.verify_lookup(&reply, problems);
        if !request["system"]["text"]
            .as_str()
            .is_some_and(|t| t.contains("## Skill list"))
        {
            problems.push("the stored request record lacks the system prompt".to_owned());
        }
    }

    /// The Developer-mode lookup, end to end through the permission engine: the stored lookup
    /// read the workspace note, and "What was sent" records each decision (the skill allowed by
    /// the skill rule, the read allowed by the Coding profile within the workspace).
    fn verify_lookup(&self, reply: &serde_json::Value, problems: &mut Vec<String>) {
        let lookup = &reply["lookups"][0];
        if lookup["tool"] != "read_file"
            || lookup["ok"] != true
            || !lookup["output"]
                .as_str()
                .is_some_and(|o| o.contains(NOTE_TEXT))
        {
            problems.push(format!(
                "the stored reply does not record the workspace lookup: tool {} ok {}",
                lookup["tool"], lookup["ok"]
            ));
        }
        let decisions: Vec<&serde_json::Value> = reply["request"]["rounds"]
            .as_array()
            .map(|r| {
                r.iter()
                    .filter_map(|x| x["permissions"].as_array())
                    .flatten()
                    .collect()
            })
            .unwrap_or_default();
        let find = |tool: &str| decisions.iter().find(|d| d["tool"] == tool);
        match find("load_skill") {
            Some(d) if d["decision"] == "allow" && d["rule"] == "skill" => {}
            other => problems.push(format!("the skill's permission decision is {other:?}")),
        }
        match find("read_file") {
            Some(d)
                if d["decision"] == "allow"
                    && d["rule"] == "profile"
                    && d["profile"] == "coding"
                    && d["capability"] == "read" => {}
            other => problems.push(format!("the lookup's permission decision is {other:?}")),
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
        if !lines.iter().any(|l| {
            l.contains("permissions decision:")
                && l.contains("tool=read_file")
                && l.contains("decision=allow")
        }) {
            problems.push("the log has no permission decision for the lookup".to_owned());
        }
        for secret in [
            PROMPT,
            THINKING,
            "Hello from the self-test",
            "fn main",
            NOTE_TEXT,
        ]
        .into_iter()
        .chain(selftest_context::SECRETS)
        .chain(selftest_history::SECRETS)
        {
            if text.contains(secret) {
                problems.push(format!("the log contains message text: {secret:?}"));
            }
        }
        if let Some(ws) = &self.workspace
            && text.contains(&*ws.to_string_lossy())
        {
            problems.push("the log contains the workspace folder's path".to_owned());
        }
        lines
    }
}

/// S11: the maths step (`js/selftest-richtext.js`): KaTeX drew the expressions from the app's
/// own files, with its fonts, kept the source, showed an unknown command as an error, and made
/// nothing that links, loads or moves out of the untrusted commands; Prism's worker coloured the
/// Rust block, and a hostile HTML block stayed text. No CSP violation while it ran.
fn verify_richtext(report: Option<&Value>, problems: &mut Vec<String>) {
    let Some(r) = report else {
        return problems.push("the page did not report the maths and code step".to_owned());
    };
    if let Some(error) = r.get("error").and_then(Value::as_str) {
        problems.push(format!("the maths and code step failed: {error}"));
    }
    let states: Vec<&str> = r["mathStates"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if states.len() != 5 || states[..3] != ["drawn"; 3] || states[3] != "error" {
        problems.push(format!("the maths was not drawn as expected: {states:?}"));
    }
    let checks = [
        ("annotation", r["annotation"] == "\\rightarrow"),
        ("MathML", r["mathml"] == true),
        ("display block", r["displayBlock"] == true),
        (
            "error title",
            r["errorTitle"].as_str().is_some_and(|t| !t.is_empty()),
        ),
        ("prices left as text", r["pricesText"] == true),
        (
            "untrusted commands inactive",
            r["untrusted"] == 0 && r["fixedStyle"] == false,
        ),
        ("KaTeX font loaded", r["katexFont"] == true),
        (
            "Rust coloured",
            r["rustColoured"] == "yes" && r["rustKeyword"] == "fn",
        ),
        ("Rust text kept", r["rustText"] == true),
        (
            "HTML block is text",
            r["htmlText"] == true && r["htmlElements"] == 0,
        ),
        ("Prism not on the page", r["prismOnPage"] == false),
    ];
    for (name, ok) in checks {
        if !ok {
            problems.push(format!("maths and code step: {name} failed: {r}"));
        }
    }
    if r["htmlColoured"] != "yes" && r["htmlColoured"] != "plain" {
        problems.push(format!("the HTML block was not handled: {r}"));
    }
    match r["cspViolations"].as_array() {
        Some(v) if v.is_empty() => {}
        _ => problems.push(format!(
            "CSP violations while drawing maths and code: {}",
            r["cspViolations"]
        )),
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
        let asked = last_question(&body);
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
    // The chat self-test's workspace folder lives beside the executable; delete it only when
    // the recorded path really is one of ours.
    if let Ok(ws) = std::fs::read_to_string(root.join(WORKSPACE_NOTE)) {
        let ws = PathBuf::from(ws.trim());
        let ours = ws
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(WORKSPACE_PREFIX));
        if ours && ws.join(NOTE_FILE).is_file() {
            let _ = std::fs::remove_dir_all(&ws);
        }
    }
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

    /// S11: the maths step's checks accept a good report (as the real WebView sent it) and
    /// name what is wrong in a bad one.
    #[test]
    fn the_richtext_check_accepts_a_good_report_and_rejects_a_bad_one() {
        let good = serde_json::json!({
            "annotation": "\\rightarrow", "cspViolations": [], "displayBlock": true,
            "errorTitle": "This maths could not be drawn.", "fixedStyle": false,
            "htmlColoured": "yes", "htmlElements": 0, "htmlText": true, "katexFont": true,
            "mathStates": ["drawn", "drawn", "drawn", "error", "drawn"], "mathml": true,
            "pricesText": true, "prismOnPage": false, "rustColoured": "yes",
            "rustKeyword": "fn", "rustText": true, "untrusted": 0
        });
        let mut problems = Vec::new();
        verify_richtext(Some(&good), &mut problems);
        assert!(problems.is_empty(), "{problems:?}");

        let mut bad = good.clone();
        bad["untrusted"] = 1.into();
        bad["cspViolations"] = serde_json::json!(["font-src https://example.com"]);
        verify_richtext(Some(&bad), &mut problems);
        assert_eq!(problems.len(), 2, "{problems:?}");
        problems.clear();
        verify_richtext(None, &mut problems);
        assert_eq!(problems.len(), 1);
    }

    /// Self-test mode never touches the owner's data: the data folder and the WebView profile
    /// are new folders under the system temp folder, and the Ollama it talks to is the fake.
    #[test]
    fn the_self_test_environment_is_a_fresh_temporary_folder_with_the_fake_ollama() {
        let env = ChatSelfTest::start(false).unwrap();
        assert!(env.workspace.is_none());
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
        let other = ChatSelfTest::start(false).unwrap();
        assert_ne!(other.root, env.root, "every run has its own folder");
        remove_root(&env.root);
        remove_root(&other.root);
        assert!(!env.root.exists());
    }

    /// The chat self-test is an existing Developer-mode owner: its settings map onto the Coding
    /// profile with Read in one workspace folder (outside the temp folder), and `remove_root`
    /// deletes that folder too.
    #[test]
    fn the_chat_self_test_seeds_a_developer_workspace_that_maps_to_coding() {
        let env = ChatSelfTest::start(true).unwrap();
        let ws = env.workspace.clone().unwrap();
        assert!(ws.join(NOTE_FILE).is_file());
        assert!(!ws.starts_with(std::env::temp_dir()));
        let settings = observatory_chats::SettingsStore::open(&env.data_dir)
            .unwrap()
            .get()
            .unwrap();
        let state = crate::permissions::engine::PermissionEngine::new(std::sync::Arc::new(
            crate::permissions::confirm::NoDialog,
        ))
        .state_for(None, Some(&settings));
        assert_eq!(
            state.profile,
            Some(crate::permissions::model::ProfileId::Coding)
        );
        assert_eq!(state.workspace.len(), 1, "{:?}", state.workspace);
        remove_root(&env.root);
        assert!(!env.root.exists());
        assert!(
            !ws.exists(),
            "the workspace folder is deleted with the root"
        );
    }
}
