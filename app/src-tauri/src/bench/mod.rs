//! H0, the Observatory Bench: one bench task through the app's **real** turn loop, headless.
//!
//! The whole module is test-only (`#[cfg(test)]` in `main.rs`), so the shipped program never
//! contains it. Its entry point is the ignored test [`bench_task_from_env`], which does nothing
//! unless `OBSERVATORY_BENCH_SPEC` names a spec file. `bench/bench.py` writes that file and runs
//! the test binary once per task; nothing in `scripts/check.ps1` or CI sets the variable.
//!
//! **The app's own code, unchanged:** the chat service is opened as `chat/bridge.rs` opens it
//! ([`ChatService::open`] with the default [`StreamConfig`]), the starter skills are seeded as
//! at start-up, Developer mode is turned on as Settings does it (`folder_add`, which runs the
//! folder policy, then `mode: developer`), and the task is sent with
//! [`ChatService::send_with_files`], the call the Send button makes. The request building, the
//! tool loop, its caps, the permission engine and the four read-only tools are therefore the
//! app's. Every setting not named in the spec keeps the app's default (lookups per reply,
//! thinking off, no generation options; the bench models carry their own context size).
//!
//! **What differs from the app:** no window; no log file and a private event log; the data
//! folder is a fresh throw-away one named by the spec, never the owner's (refused below); and
//! no native confirmation, so nothing can be raised (the bench never needs to).
//!
//! **H2, changes:** the bench stands in for the owner. It sets the edit approval to "Allow in
//! the workspace folders" in its own throw-away settings, and answers "Allow once" to the
//! changes that are always asked about (moving, deleting, replacing a whole file) **only** when
//! every path of the change lies inside the task's copy; anything else it is asked is denied.
//! This is test-only code: nothing in the shipped app answers for the owner.
//!
//! **Measured per task:** the final answer, steps (requests to Ollama), tool calls, tool-format
//! errors, tokens in and out, wall time, time to first token and peak VRAM (through
//! `observatory_core::gpu`, the Monitor's own `nvidia-smi` reader).

use crate::chat::service::ChatService;
use crate::dev::tools as dev_tools;
use crate::paths::AppPaths;
use observatory_chats::{JsonValue, SettingsStore};
use observatory_core::gpu::GpuMonitor;
use observatory_ollama::{OllamaClient, StreamConfig};
use serde_json::{Map, Value, json};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

/// The environment variable naming the spec file (set only by `bench/bench.py`).
pub const SPEC_ENV: &str = "OBSERVATORY_BENCH_SPEC";
/// The real Ollama, as the app reaches it (there is no address override).
pub const OLLAMA: ([u8; 4], u16) = ([127, 0, 0, 1], 11434);
/// How long a stopped reply may take to save itself before the run gives up on it.
const STOP_GRACE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Approvals {
    #[default]
    Strict,
    Owner,
}

/// One task for the runner.
#[derive(Clone, Debug)]
pub struct Spec {
    pub model: String,
    pub prompt: String,
    /// The task's throw-away copy, allowed as the one Developer-mode folder.
    pub workspace: PathBuf,
    /// A fresh, empty (or missing) data folder for this task.
    pub data_dir: PathBuf,
    /// Where the report is written.
    pub out: PathBuf,
    /// After this the reply is stopped, as the Stop button does.
    pub timeout: Duration,
    /// Start with the app's fresh settings instead of configuring Coding.
    pub first_run: bool,
    /// Lookups per reply in the Coding arm; `None` uses the historical bench cap.
    pub max_lookups: Option<u64>,
    /// The port of the bench's capture proxy on 127.0.0.1 (it forwards to the real Ollama);
    /// `None` talks to Ollama directly. Only a loopback port can be named here, and this
    /// is test-only code: the app itself still has no address override.
    pub ollama_port: Option<u16>,
    /// H1: the model's tool-profile overrides, as Settings › Generation › Tool use stores them
    /// (`{"thinking": "on"}`); `None` keeps the profile's defaults.
    pub tools: Option<Value>,
    pub effort: crate::dev::effort::Effort,
    pub mode: crate::permissions::mode::Mode,
    pub(crate) approvals: Approvals,
}

impl Spec {
    pub fn from_json(v: &Value) -> Result<Self, String> {
        let text = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("spec: `{k}` must be text"))
        };
        Ok(Self {
            model: text("model")?,
            first_run: v.get("first_run").and_then(Value::as_bool).unwrap_or(false),
            effort: crate::dev::effort::Effort::parse(v["effort"].as_str().unwrap_or("medium"))
                .ok_or("spec: unknown effort")?,
            mode: crate::permissions::mode::Mode::parse(v["mode"].as_str().unwrap_or("manual"))
                .ok_or("spec: unknown permission mode")?,
            approvals: match v.get("approvals") {
                None => Approvals::Strict,
                Some(value) => match value.as_str() {
                    Some("strict") => Approvals::Strict,
                    Some("owner") => Approvals::Owner,
                    _ => return Err("spec: unknown approval policy".to_owned()),
                },
            },
            prompt: text("prompt")?,
            workspace: PathBuf::from(text("workspace")?),
            data_dir: PathBuf::from(text("data_dir")?),
            out: PathBuf::from(text("out")?),
            timeout: Duration::from_secs(
                v.get("timeout_secs").and_then(Value::as_u64).unwrap_or(300),
            ),
            max_lookups: v.get("max_lookups").and_then(Value::as_u64),
            tools: match v.get("tools") {
                None | Some(Value::Null) => None,
                Some(t) => {
                    // Checked as Settings checks it.
                    crate::dev::model_profiles::check_changes(t)
                        .map_err(|e| format!("spec: `tools`: {e}"))?;
                    Some(t.clone())
                }
            },
            ollama_port: match v.get("ollama_port") {
                None | Some(Value::Null) => None,
                Some(p) => Some(
                    p.as_u64()
                        .and_then(|n| u16::try_from(n).ok())
                        .filter(|n| *n != 0)
                        .ok_or("spec: `ollama_port` must be a port number")?,
                ),
            },
        })
    }

    /// Where the runner sends its Ollama requests: always 127.0.0.1.
    pub fn ollama_addr(&self) -> SocketAddr {
        SocketAddr::from((OLLAMA.0, self.ollama_port.unwrap_or(OLLAMA.1)))
    }
}

/// The owner's real data folders (`%APPDATA%\com.zead.observatory`, Linux's
/// `~/.local/share/com.zead.observatory`). A bench data folder may not be, contain or sit
/// inside any of them.
fn real_data_dirs() -> Vec<PathBuf> {
    let id = "com.zead.observatory";
    let mut out = Vec::new();
    for prefix in ["", "OBSERVATORY_BENCH_REAL_"] {
        for var in ["APPDATA", "LOCALAPPDATA", "XDG_DATA_HOME"] {
            if let Some(base) = std::env::var_os(format!("{prefix}{var}")) {
                out.push(PathBuf::from(base).join(id));
            }
        }
        if let Some(home) = std::env::var_os(format!("{prefix}HOME")) {
            out.push(PathBuf::from(home).join(".local").join("share").join(id));
        }
    }
    out
}

/// Refuses a data folder that is, holds or sits inside the owner's, or that already has files.
pub fn check_data_dir(dir: &Path, real: &[PathBuf]) -> Result<(), String> {
    if !dir.is_absolute() {
        return Err("the bench data folder must be a full path".to_owned());
    }
    let dir_n = crate::dev::policy::norm(dir);
    for r in real {
        let r = crate::dev::policy::norm(r);
        if crate::dev::policy::is_within(&dir_n, &r) || crate::dev::policy::is_within(&r, &dir_n) {
            return Err(format!(
                "refused: {} is the app's real data folder or overlaps it",
                dir.display()
            ));
        }
    }
    if let Ok(mut entries) = std::fs::read_dir(dir)
        && entries.next().is_some()
    {
        return Err(format!(
            "refused: the bench data folder {} is not empty (each task gets a fresh one)",
            dir.display()
        ));
    }
    Ok(())
}

/// Runs one task against the Ollama at `addr` and returns its report. `gpu` samples VRAM.
pub fn run(spec: &Spec, addr: SocketAddr, gpu: bool) -> Result<Value, String> {
    check_data_dir(&spec.data_dir, &real_data_dirs())?;
    std::fs::create_dir_all(&spec.data_dir)
        .map_err(|e| format!("could not make the data folder: {e}"))?;
    let paths = AppPaths::under(&spec.data_dir);
    let settings =
        Arc::new(SettingsStore::open(&paths.data).map_err(|e| format!("settings: {e}"))?);
    let client = OllamaClient::new(addr).map_err(|e| e.to_string())?;
    // As `chat/bridge.rs` (without the window's logger, picker and confirmer).
    let service = Arc::new(
        ChatService::open(
            &paths,
            Arc::clone(&settings),
            client,
            StreamConfig::default(),
        )?
        .with_confirmer(Arc::new(BenchConfirmer))
        .with_bench_workspace(spec.workspace.clone(), spec.approvals),
    );
    // As start-up: the starter skills, so `load_skill` is offered as in the app.
    crate::skills::store::seed_starters(&paths.skills)
        .map_err(|e| format!("starter skills: {e}"))?;
    if !spec.first_run {
        // As Settings › Developer mode: the folder through the folder policy, then the mode.
        let folder = spec.workspace.to_string_lossy().into_owned();
        crate::dev::service::folder_add(&settings, &json!({ "path": folder }))
            .map_err(|e| format!("the task folder was refused by the folder policy: {e}"))?;
        settings
            .update(|s| {
                s.set("mode", "developer");
                s.set(crate::dev::effort::DEFAULT_KEY, spec.effort.id());
                s.set("maxLookups", spec.max_lookups.unwrap_or(50));
                if let Some(t) = &spec.tools {
                    s.per_model_mut().insert(
                        spec.model.as_str(),
                        JsonValue::from(json!({ (crate::settings::service::TOOLS_KEY): t })),
                    );
                }
            })
            .map_err(|e| format!("settings: {e}"))?;

        crate::permissions::service::set_mode(&service, None, spec.mode.id(), false)?;
    }
    if addr.port() == 11434 || spec.ollama_port.is_some() {
        let scratch = std::env::current_dir().map_err(|e| e.to_string())?;
        if spec.workspace != scratch.join("repo")
            || spec.data_dir != scratch.join("observatory-data")
            || !scratch
                .canonicalize()
                .map_err(|e| e.to_string())?
                .starts_with(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../bench/work")
                        .canonicalize()
                        .map_err(|e| e.to_string())?,
                )
            || std::fs::symlink_metadata(&spec.workspace).is_ok_and(|m| m.is_symlink())
        {
            return Err("Bench permissions are restricted to a materialised task copy.".into());
        }
    }
    let sampler = gpu.then(VramSampler::start);
    let started = Instant::now();
    let first_output = Arc::new(AtomicU64::new(0));
    let (tx, rx) = mpsc::channel::<Value>();
    let seen_first = Arc::clone(&first_output);
    let sink = Box::new(move |event: Value| {
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if matches!(kind, "text_delta" | "reasoning_delta")
            && seen_first.load(Ordering::SeqCst) == 0
        {
            let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            seen_first.store(ms.max(1), Ordering::SeqCst);
        }
        let _ = tx.send(event);
    });
    let start = service.send_with_files(None, &spec.prompt, &spec.model, &[], sink)?;
    let chat_id = start
        .pointer("/chat/id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();

    let mut timed_out = false;
    let mut deadline = started + spec.timeout;
    let mut asks_answered: Vec<Value> = Vec::new();
    let mut request = None;
    let mut saved = loop {
        let now = Instant::now();
        if now >= deadline {
            if timed_out {
                return Err("the reply did not save itself after Stop".to_owned());
            }
            timed_out = true;
            service.stop(&chat_id);
            deadline = now + STOP_GRACE;
        }
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(e) if matches!(e["type"].as_str(), Some("saved" | "save_failed")) => break e,
            Ok(mut e) if e["type"] == "bench_request" => {
                request = Some(e["request"].take());
            }
            Ok(e) if e["type"] == "lookup" && e["lookup"]["status"] == "asking" => {
                let allow = change_inside(&e["lookup"], &spec.workspace)
                    || command_inside(&e["lookup"], &spec.workspace, spec.approvals);
                let id = e["lookup"]["id"].as_str().unwrap_or_default();
                let answer = if allow && e["lookup"]["scope"]["canTrustProject"] == true {
                    crate::chat::service::Answer::TrustProject
                } else if allow {
                    crate::chat::service::Answer::Once
                } else {
                    crate::chat::service::Answer::Deny
                };
                asks_answered.push(json!({ "tool": e["lookup"]["tool"], "allowed": allow }));
                let _ = service.answer_lookup_scoped(&chat_id, id, answer);
            }
            Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("the reply ended without saving".to_owned());
            }
        }
    };
    let wall_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let vram = sampler.map(VramSampler::finish);
    let mut message = saved["message"].take();
    message["request"] = request.ok_or("the bench request record was not exported")?;
    let mut report = report_of(&message);
    let o = report.as_object_mut().expect("an object");
    o.insert("model".into(), Value::from(spec.model.clone()));
    o.insert("wall_ms".into(), Value::from(wall_ms));
    o.insert("timed_out".into(), Value::Bool(timed_out));
    o.insert("asks_answered".into(), Value::from(asks_answered));
    let first = first_output.load(Ordering::SeqCst);
    o.insert(
        "first_output_ms".into(),
        if first == 0 {
            Value::Null
        } else {
            Value::from(first)
        },
    );
    o.insert(
        "save_failed".into(),
        Value::Bool(saved["type"] == "save_failed"),
    );
    let (peak, total) = vram.unwrap_or((None, None));
    o.insert("vram_peak_mib".into(), json!(peak));
    o.insert("vram_total_mib".into(), json!(total));
    o.insert(
        "vram_source".into(),
        Value::from(if gpu {
            observatory_core::gpu::GPU_SOURCE
        } else {
            "off"
        }),
    );
    Ok(report)
}

/// The report for one saved reply: the answer, the steps and calls, the format errors and the
/// token counts, read from the request record before the chat storage size limit is applied.
pub fn report_of(message: &Value) -> Value {
    let rounds = message
        .pointer("/request/rounds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let schemas = schemas();
    let mut calls = Vec::new();
    let mut kinds: Map<String, Value> = Map::new();
    let bump = |kinds: &mut Map<String, Value>, k: &str| {
        let n = kinds.get(k).and_then(Value::as_u64).unwrap_or(0);
        kinds.insert(k.to_owned(), Value::from(n + 1));
    };
    let mut tokens_in = 0u64;
    let mut tokens_out = 0u64;
    for (i, r) in rounds.iter().enumerate() {
        tokens_in += r["promptTokens"].as_u64().unwrap_or(0);
        tokens_out += r["outputTokens"].as_u64().unwrap_or(0);
        let offered: Vec<&str> = r["toolsOffered"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        // One result per call, in order; a "dropped calls" line is not a call's.
        let mut results = r["results"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|x| x["tool"] != "(tool calls)")
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
            .into_iter();
        for c in r["toolCalls"].as_array().map_or(&[][..], Vec::as_slice) {
            let name = c["name"].as_str().unwrap_or_default();
            let fault = call_fault(name, &c["args"], &offered, &schemas);
            if let Some(k) = fault {
                bump(&mut kinds, k);
            }
            let result = results.next().unwrap_or(Value::Null);
            calls.push(json!({
                "round": i,
                "name": name,
                "args": c["args"],
                "format_error": fault,
                "status": result.get("status"),
                "result_head": result.get("head"),
            }));
        }
    }
    // A tool call Ollama itself could not read fails the request.
    let error = message["error"].as_str();
    if let Some(e) = error {
        let lower = e.to_ascii_lowercase();
        // Ollama's own words when it can't parse a call: "tool call", or (Qwen's XML-style
        // calls) an "XML syntax error".
        if lower.contains("tool call")
            || lower.contains("tool_call")
            || lower.contains("xml syntax error")
        {
            bump(&mut kinds, "unparsed_tool_call");
        }
    }
    let format_errors: u64 = kinds.values().filter_map(Value::as_u64).sum();
    // H1: the tool profile, the corrections sent and why lookups stopped (the record's `tools`).
    let tools = message
        .pointer("/request/tools")
        .cloned()
        .unwrap_or(Value::Null);
    let stopped = tools.get("stopped").and_then(Value::as_str);
    let changes_used = tools.get("changesUsed").cloned().unwrap_or(Value::Null);
    let stop_reason = message.pointer("/agent/stop");
    let budget_hit = stop_reason == Some(&json!("outOfSteps"))
        || stopped == Some("budget")
        || calls.iter().any(|c| {
            c["result_head"]
                .as_str()
                .is_some_and(|h| h.to_ascii_lowercase().contains("lookup limit reached"))
        });
    let corrections = tools
        .get("corrections")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let thinking_rounds = rounds.iter().filter(|r| r["think"] == true).count();
    json!({
        "tool_profile": tools.get("profile"),
        "tool_thinking": tools.get("thinking"),
        "tool_budget": tools.get("budget"),
        "corrections": corrections,
        "lookups_stopped": stopped,
        "changes_used": changes_used,
        "budget_hit": budget_hit,
        "thinking_rounds": thinking_rounds,
        "answer": message["content"].as_str().unwrap_or_default(),
        "stop_reason": stop_reason,
        "thinking_chars": message["thinking"].as_str().map_or(0, |t| t.chars().count()),
        "stopped": message["stopped"].as_bool().unwrap_or(false),
        "error": error,
        "error_kind": message.get("errorKind"),
        "steps": rounds.len(),
        "tool_calls": calls.len(),
        "calls": calls,
        "format_errors": format_errors,
        "format_error_kinds": kinds,
        "tokens_in": tokens_in,
        "tokens_out": tokens_out,
        "ttft_ms": rounds.first().and_then(|r| r["firstTokenMs"].as_u64()),
        "load_ms": rounds.first().and_then(|r| r["loadMs"].as_u64()),
        "lookups": message.get("lookups"),
        "agent": message.get("agent"),
        "commands": message.pointer("/request/commands"),
        "mode": message.pointer("/request/mode"),
        // What was sent, as the app records it: the generation options and the thinking switch
        // (null when the model cannot think), for the report's fairness section.
        "sent": json!({
            "options": message.pointer("/request/options"),
            "think": message.pointer("/request/think"),
        }),
        // The whole transcript, for reading failures: the system prompt, every round's calls
        // and result starts, the tool results sent back (`extra`) and the lookups' outputs.
        "transcript": message.get("request"),
        "rounds": rounds,
    })
}

struct BenchConfirmer;
impl crate::permissions::confirm::Confirmer for BenchConfirmer {
    fn confirm(
        &self,
        _: &crate::permissions::confirm::ConfirmPrompt,
    ) -> crate::permissions::confirm::Confirmation {
        crate::permissions::confirm::Confirmation::Confirmed
    }
}

/// Whether the bench approval policy covers this command in the task workspace.
pub(crate) fn command_inside(lookup: &Value, workspace: &Path, approvals: Approvals) -> bool {
    use crate::dev::policy::is_within;
    if lookup.pointer("/scope/kind").and_then(Value::as_str) != Some("command") {
        return false;
    }
    let call = &lookup["args"];
    let Some(cwd) = call["cwd"].as_str().map(Path::new) else {
        return false;
    };
    if !is_within(cwd, workspace) || approvals == Approvals::Strict && !is_within(workspace, cwd) {
        return false;
    }
    let Some(args) = call["args"]
        .as_array()
        .and_then(|a| a.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
    else {
        return false;
    };
    let program = call["program"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let program = program.strip_suffix(".exe").unwrap_or(&program);
    let check_source = |file, extensions: &[&str]| {
        if approvals == Approvals::Strict {
            return crate::dev::code_checks::source_file(workspace, workspace, file, extensions);
        }
        !file.starts_with('-')
            && cwd.join(file).to_str().is_some_and(|path| {
                crate::dev::code_checks::source_file(workspace, workspace, path, extensions)
            })
    };
    match (program, args.as_slice()) {
        ("python", ["-P", "-s", "-S", "-m", "py_compile", files @ ..]) => {
            return !files.is_empty() && files.iter().all(|file| check_source(file, &["py"]));
        }
        ("node", ["--check", file]) => return check_source(file, &["js", "mjs", "cjs"]),
        _ => {}
    }
    if approvals == Approvals::Owner {
        return match (program, args.as_slice()) {
            ("python", ["-m", "pytest", ..]) => true,
            ("python", ["-m", "py_compile", files @ ..]) => {
                !files.is_empty() && files.iter().all(|file| check_source(file, &["py"]))
            }
            ("python", [file, ..]) => check_source(file, &["py"]),
            ("node", ["--test", ..]) => {
                let words = args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
                !crate::dev::commands::inline_code(Path::new(program), &words)
            }
            ("node", [file, ..]) => check_source(file, &["js", "mjs", "cjs"]),
            ("pytest", _)
            | ("cargo", ["test" | "check" | "build" | "run" | "clippy" | "fmt", ..]) => true,
            _ => false,
        };
    }
    matches!(
        (program, args.as_slice()),
        (
            "python",
            ["-m", "pytest"]
                | ["-m", "pytest", "-q"]
                | ["-m", "pytest", "-v"]
                | ["-m", "pytest", "-v", "--tb=short"]
                | ["-m", "pytest", "-q", "-p", "no:cacheprovider"]
        ) | ("node", ["--test"] | ["run-tests.mjs"])
            | ("pytest", [] | ["-q"])
            | (
                "cargo",
                ["test"]
                    | ["check", "--offline"]
                    | ["check", "--locked", "--offline"]
                    | ["test", "--offline"]
                    | ["test", "--locked", "--offline"]
                    | ["test", "--", "--include-ignored"]
                    | ["test", "--offline", "--", "--include-ignored"]
                    | ["test", "--offline", "-q", "--", "--include-ignored"]
                    | ["test", "--locked", "--offline", "--", "--include-ignored"]
                    | [
                        "test",
                        "--locked",
                        "--offline",
                        "-q",
                        "--",
                        "--include-ignored"
                    ]
            )
    )
}

/// H2: whether an asked-about lookup is a change whose every path lies inside the task's copy
/// (the only asks the bench answers with Allow).
pub fn change_inside(lookup: &Value, workspace: &Path) -> bool {
    let change = &lookup["change"];
    if lookup.pointer("/scope/kind").and_then(Value::as_str) != Some("change")
        || !change.is_object()
    {
        return false;
    }
    let root = crate::dev::policy::norm(workspace);
    let inside = |v: &Value| {
        v.as_str().is_some_and(|p| {
            let p = Path::new(p);
            p.is_absolute() && crate::dev::policy::is_within(&crate::dev::policy::norm(p), &root)
        })
    };
    inside(&change["path"]) && (change["to"].is_null() || inside(&change["to"]))
}

/// The tools' parameter schemas, from the definitions the app offers (H2: the write tools too).
fn schemas() -> Vec<(String, Value)> {
    dev_tools::tool_definitions()
        .into_iter()
        .chain(crate::dev::edits::tool_definitions())
        .chain(std::iter::once(crate::dev::commands::definition()))
        .filter_map(|t| {
            let name = t.pointer("/function/name")?.as_str()?.to_owned();
            Some((name, t.pointer("/function/parameters")?.clone()))
        })
        .collect()
}

/// Why a recorded call is malformed, or `None`: a tool that was not offered, arguments that
/// are not a JSON object, arguments cut for size, a required argument missing or blank, or an
/// argument of the wrong type. A call that is well formed but finds nothing is not a format
/// error.
pub fn call_fault(
    name: &str,
    args: &Value,
    offered: &[&str],
    schemas: &[(String, Value)],
) -> Option<&'static str> {
    if !offered.contains(&name) {
        return Some("unknown_tool");
    }
    let parsed = match args {
        Value::Null => json!({}),
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(v @ Value::Object(_)) => v,
            _ => return Some("bad_json"),
        },
        Value::Object(_) => args.clone(),
        _ => return Some("bad_json"),
    };
    if parsed.get("note").is_some() && parsed.as_object().is_some_and(|o| o.len() == 1) {
        return Some("oversized_arguments");
    }
    let Some((_, schema)) = schemas.iter().find(|(n, _)| n == name) else {
        return None; // load_skill: its name list is checked by the skills session
    };
    for req in schema["required"].as_array().map_or(&[][..], Vec::as_slice) {
        let key = req.as_str().unwrap_or_default();
        match parsed.get(key) {
            None | Some(Value::Null) => return Some("missing_argument"),
            Some(Value::String(s)) if s.trim().is_empty() => return Some("missing_argument"),
            _ => {}
        }
    }
    let props = schema["properties"].as_object();
    for (key, value) in parsed.as_object().into_iter().flatten() {
        let Some(kind) = props
            .and_then(|p| p.get(key))
            .and_then(|p| p["type"].as_str())
        else {
            continue; // extra keys are ignored by the tools
        };
        let fits = match kind {
            "string" => value.is_string(),
            "integer" => value.is_i64() || value.is_u64(),
            _ => true,
        };
        if !fits && !value.is_null() {
            return Some("wrong_type");
        }
    }
    None
}

/// Samples VRAM in use through the Monitor's reader while a task runs.
struct VramSampler {
    stop: Arc<AtomicBool>,
    worker: std::thread::JoinHandle<(Option<u64>, Option<u64>)>,
}

impl VramSampler {
    fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let worker = std::thread::spawn(move || {
            let monitor = GpuMonitor::start();
            let reader = monitor.reader();
            let (mut peak, mut total) = (None::<u64>, None::<u64>);
            loop {
                if let Some(r) = reader.latest(Instant::now()) {
                    let mib = |b: u64| b / (1024 * 1024);
                    if let Some(used) = r.memory_used_bytes.map(mib) {
                        peak = Some(peak.map_or(used, |p| p.max(used)));
                    }
                    total = r.memory_total_bytes.map(mib).or(total);
                }
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            drop(monitor);
            (peak, total)
        });
        Self { stop, worker }
    }

    fn finish(self) -> (Option<u64>, Option<u64>) {
        self.stop.store(true, Ordering::SeqCst);
        self.worker.join().unwrap_or((None, None))
    }
}

/// The bench's entry point: one task from the spec file named by `OBSERVATORY_BENCH_SPEC`,
/// against the real Ollama. Without the variable it does nothing, so `cargo test -- --ignored`
/// never reaches Ollama through it.
#[test]
#[ignore = "H0 bench: run by bench/bench.py with OBSERVATORY_BENCH_SPEC"]
fn bench_task_from_env() {
    let Some(path) = std::env::var_os(SPEC_ENV) else {
        eprintln!("{SPEC_ENV} is not set: nothing to run");
        return;
    };
    let text = std::fs::read_to_string(&path).expect("the spec file");
    let value: Value = serde_json::from_str(&text).expect("the spec is JSON");
    let spec = Spec::from_json(&value).expect("a valid spec");
    let report = match run(&spec, spec.ollama_addr(), true) {
        Ok(r) => r,
        Err(e) => json!({ "runner_error": e }),
    };
    let body = serde_json::to_string_pretty(&report).expect("JSON");
    std::fs::write(&spec.out, body).expect("the report is written");
}
