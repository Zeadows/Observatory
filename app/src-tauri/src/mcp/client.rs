//! A small MCP client over a program's standard input and output: one JSON message per line,
//! `initialize`, `tools/list`, `tools/call` and `notifications/cancelled`, for one protocol
//! version. Written for this app; no crate.
//!
//! Everything read here is untrusted. A line over [`MAX_MESSAGE`], a line that is not a JSON
//! object, or an answer of the wrong shape ends the plug-in. A request from the plug-in
//! (sampling, roots, elicitation) is refused, except `ping`, which is answered. Nothing the
//! plug-in says about itself (its name, instructions) is used.
//!
//! Threads: one reads messages, one writes them (so a plug-in that stops reading can never
//! block a reply), one drains the error output, keeping its first lines for a failed start.

use observatory_core::child::OwnedTree;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The one protocol version spoken.
pub const PROTOCOL: &str = "2025-06-18";
/// The largest message taken from a plug-in.
pub const MAX_MESSAGE: usize = 4 * 1024 * 1024;
/// How much of its error output a failed start shows.
const STDERR_LINES: usize = 5;
const STDERR_LINE: usize = 300;
/// Messages waiting to be written before a plug-in counts as not reading.
const OUTBOX: usize = 64;
/// The whole tool list, all pages together, as JSON text.
pub const MAX_LIST: usize = 8 * 1024 * 1024;
/// The longest id a request from the plug-in may have; the answer repeats it.
const MAX_ID: usize = 128;
/// Answers to its requests waiting to be written.
const MAX_REPLIES: usize = 8;
const POLL: Duration = Duration::from_millis(25);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How one request ended without an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fail {
    /// The plug-in answered with an error (its own words, untrusted).
    Error(String),
    Timeout,
    Cancelled,
    /// The plug-in ended or broke the protocol: why, in plain words.
    Gone(String),
}

type Answer = Result<Value, String>;

#[derive(Default)]
struct Shared {
    /// Messages to the plug-in; taken to close its input.
    outbox: Mutex<Option<SyncSender<Outgoing>>>,
    /// Answers to the plug-in's own requests that are not written yet.
    replies: Arc<AtomicUsize>,
    waiting: Mutex<HashMap<u64, Sender<Answer>>>,
    /// Why the connection is over (the first reason stays).
    gone: Mutex<Option<String>>,
    /// The plug-in said its tool list changed.
    tools_changed: AtomicBool,
    stderr: Mutex<Vec<String>>,
}

/// One line to write, and whether it answers a request from the plug-in.
struct Outgoing {
    text: String,
    reply: bool,
}

impl Shared {
    fn send(&self, message: &Value) -> Result<(), String> {
        self.put(message, false)
    }

    /// Answers a request from the plug-in. One that asks faster than it reads is ended.
    fn reply(&self, message: &Value) -> Result<(), String> {
        if self.replies.fetch_add(1, Ordering::SeqCst) >= MAX_REPLIES {
            return Err("It asks faster than it reads the answers.".to_owned());
        }
        self.put(message, true)
    }

    fn put(&self, message: &Value, reply: bool) -> Result<(), String> {
        let outbox = lock(&self.outbox);
        let Some(sender) = outbox.as_ref() else {
            return Err("The plug-in was stopped.".to_owned());
        };
        let outgoing = Outgoing {
            text: message.to_string(),
            reply,
        };
        sender.try_send(outgoing).map_err(|e| match e {
            TrySendError::Full(_) => "The plug-in stopped reading its input.".to_owned(),
            TrySendError::Disconnected(_) => "The plug-in ended.".to_owned(),
        })
    }

    fn end(&self, why: &str) {
        lock(&self.gone).get_or_insert_with(|| why.to_owned());
        lock(&self.waiting).clear(); // every waiting request sees its sender go
    }
}

/// A started plug-in's connection. Dropping it ends the whole process tree.
pub struct Connection {
    tree: Mutex<OwnedTree>,
    pid: u32,
    shared: Arc<Shared>,
    next_id: AtomicU64,
}

impl Connection {
    /// Takes over a started program's pipes.
    pub fn new(mut tree: OwnedTree) -> Result<Self, String> {
        let pid = tree.id();
        let child = tree.child_mut();
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err("Its input and output could not be opened.".to_owned());
        };
        let shared = Arc::new(Shared::default());
        let (tx, rx) = mpsc::sync_channel(OUTBOX);
        let spawn = |name: &str, f: Box<dyn FnOnce() + Send>| {
            std::thread::Builder::new()
                .name(format!("plugin-{name}"))
                .spawn(f)
                .map(|_| ())
                .map_err(|e| format!("Observatory could not start a thread: {e}"))
        };
        spawn(
            "write",
            Box::new({
                let replies = Arc::clone(&shared.replies);
                move || write_loop(stdin, &rx, &replies)
            }),
        )?;
        *lock(&shared.outbox) = Some(tx);
        let reader = Arc::clone(&shared);
        spawn("read", Box::new(move || read_loop(stdout, &reader)))?;
        let errors = Arc::clone(&shared);
        spawn("errors", Box::new(move || stderr_loop(stderr, &errors)))?;
        Ok(Self {
            tree: Mutex::new(tree),
            pid,
            shared,
            next_id: AtomicU64::new(1),
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// How many processes the plug-in has now, its own children included.
    pub fn processes(&self) -> Option<u32> {
        lock(&self.tree).active_processes()
    }

    pub fn gone(&self) -> Option<String> {
        lock(&self.shared.gone).clone()
    }

    pub fn first_errors(&self) -> Vec<String> {
        lock(&self.shared.stderr).clone()
    }

    /// Whether the plug-in said its tools changed since this was last asked.
    pub fn take_tools_changed(&self) -> bool {
        self.shared.tools_changed.swap(false, Ordering::SeqCst)
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.shared
            .send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    /// Sends one request and waits for its answer, Stop or `timeout`. On Stop or timeout the
    /// plug-in is told (`notifications/cancelled`) and given `grace` to answer anyway; that
    /// late answer is thrown away. Returns, besides the outcome, whether the plug-in is still
    /// busy with it (then the caller ends it).
    pub fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        grace: Duration,
        stopped: &dyn Fn() -> bool,
    ) -> (Result<Value, Fail>, bool) {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        lock(&self.shared.waiting).insert(id, tx);
        let gone = || {
            Fail::Gone(
                self.gone()
                    .unwrap_or_else(|| "The plug-in ended.".to_owned()),
            )
        };
        // Checked after the entry is in: an end before that would never reach it.
        if self.gone().is_some() {
            lock(&self.shared.waiting).remove(&id);
            return (Err(gone()), false);
        }
        let sent = self
            .shared
            .send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        if let Err(why) = sent {
            lock(&self.shared.waiting).remove(&id);
            self.shared.end(&why);
            return (Err(gone()), false);
        }
        let deadline = Instant::now() + timeout;
        let fail = loop {
            match rx.recv_timeout(POLL) {
                Ok(answer) => return (answer.map_err(Fail::Error), false),
                Err(RecvTimeoutError::Disconnected) => return (Err(gone()), false),
                Err(RecvTimeoutError::Timeout) => {
                    if stopped() {
                        break Fail::Cancelled;
                    }
                    if Instant::now() >= deadline {
                        break Fail::Timeout;
                    }
                }
            }
        };
        let reason = if fail == Fail::Cancelled {
            "stopped by the user"
        } else {
            "timed out"
        };
        let _ = self.notify(
            "notifications/cancelled",
            json!({"requestId": id, "reason": reason}),
        );
        let busy = matches!(rx.recv_timeout(grace), Err(RecvTimeoutError::Timeout));
        lock(&self.shared.waiting).remove(&id);
        (Err(fail), busy)
    }

    /// The opening exchange. Any other protocol version ends it.
    pub fn initialize(&self, timeout: Duration, stopped: &dyn Fn() -> bool) -> Result<(), Fail> {
        let (answer, _) = self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL,
                "capabilities": {},
                "clientInfo": {"name": "observatory", "version": env!("CARGO_PKG_VERSION")},
            }),
            timeout,
            Duration::ZERO,
            stopped,
        );
        let answer = answer?;
        match answer["protocolVersion"].as_str() {
            Some(PROTOCOL) => {}
            Some(other) => {
                let other: String = super::config::clean_text(other).chars().take(20).collect();
                return Err(Fail::Gone(format!(
                    "It speaks protocol version {other}. Observatory speaks {PROTOCOL}."
                )));
            }
            None => return Err(Fail::Gone(NOT_MCP.to_owned())),
        }
        self.notify("notifications/initialized", json!({}))
            .map_err(Fail::Gone)
    }

    /// Every tool the plug-in lists (all pages), as it sent them.
    pub fn list_tools(
        &self,
        timeout: Duration,
        stopped: &dyn Fn() -> bool,
    ) -> Result<Vec<Value>, Fail> {
        let deadline = Instant::now() + timeout;
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        let mut size = 0;
        loop {
            let params = cursor
                .as_ref()
                .map_or_else(|| json!({}), |c| json!({"cursor": c}));
            let left = deadline.saturating_duration_since(Instant::now());
            let (answer, _) = self.request("tools/list", params, left, Duration::ZERO, stopped);
            let answer = answer?;
            let Some(page) = answer["tools"].as_array() else {
                return Err(Fail::Gone("Its tool list could not be read.".to_owned()));
            };
            size += answer.to_string().len();
            if size > MAX_LIST {
                return Err(Fail::Gone(
                    "Its tool list is over 8 MB, so it was stopped.".to_owned(),
                ));
            }
            tools.extend(page.iter().cloned());
            if tools.len() > super::config::MAX_TOOLS {
                return Err(Fail::Gone(format!(
                    "It lists more than {} tools.",
                    super::config::MAX_TOOLS
                )));
            }
            match answer["nextCursor"].as_str().filter(|c| !c.is_empty()) {
                Some(next) if !page.is_empty() && cursor.as_deref() != Some(next) => {
                    cursor = Some(next.to_owned());
                }
                _ => return Ok(tools),
            }
        }
    }

    /// Ends the plug-in: its input is closed, it gets `grace` to end by itself, then the whole
    /// tree is killed (also when the first process ended but left others running).
    pub fn close(&self, grace: Duration, why: &str) {
        self.shared.end(why);
        lock(&self.shared.outbox).take();
        let until = Instant::now() + grace;
        loop {
            let mut tree = lock(&self.tree);
            if tree.exited().is_some() || Instant::now() >= until {
                tree.terminate(Duration::from_secs(1));
                return;
            }
            drop(tree);
            std::thread::sleep(POLL);
        }
    }
}

const NOT_MCP: &str = "What it wrote isn’t the plug-in protocol, so it was stopped. Is this really an MCP server for standard input and output?";

fn write_loop(mut stdin: impl Write, messages: &Receiver<Outgoing>, replies: &AtomicUsize) {
    for message in messages {
        // `to_string` never writes a line break inside a message.
        if stdin
            .write_all(message.text.as_bytes())
            .and_then(|()| stdin.write_all(b"\n"))
            .and_then(|()| stdin.flush())
            .is_err()
        {
            return;
        }
        if message.reply {
            replies.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Reads one line of at most `max` bytes. `Ok(None)` at the end of the output, `Err` when the
/// line is longer (or reading failed).
fn read_line(reader: &mut impl BufRead, max: usize) -> Result<Option<Vec<u8>>, ()> {
    let mut line = Vec::new();
    let n = reader
        .by_ref()
        .take(max as u64 + 1)
        .read_until(b'\n', &mut line)
        .map_err(|_| ())?;
    if n == 0 {
        return Ok(None);
    }
    if line.last() == Some(&b'\n') {
        line.pop();
    } else if line.len() > max {
        return Err(());
    }
    Ok(Some(line))
}

fn read_loop(stdout: impl Read, shared: &Shared) {
    let mut reader = BufReader::new(stdout);
    let why = loop {
        let line = match read_line(&mut reader, MAX_MESSAGE) {
            Ok(None) => break "The plug-in ended.",
            Err(()) => {
                break "It sent a message over 4 MB (or one that could not be read), so it was stopped.";
            }
            Ok(Some(line)) => line,
        };
        if lock(&shared.gone).is_some() {
            continue; // closing: read on so it is never stuck writing
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Some(message) = serde_json::from_slice::<Value>(&line)
            .ok()
            .filter(|m| m.is_object() && m["jsonrpc"] == "2.0")
        else {
            break NOT_MCP;
        };
        let method = message["method"].as_str();
        match (method, message.get("id")) {
            // A request from the plug-in: only `ping` is answered.
            (Some(method), Some(id)) if id.is_string() || id.is_number() => {
                if id.as_str().is_some_and(|id| id.len() > MAX_ID) {
                    break "It sent a request with an oversized id, so it was stopped.";
                }
                let reply = if method == "ping" {
                    json!({"jsonrpc": "2.0", "id": id, "result": {}})
                } else {
                    json!({"jsonrpc": "2.0", "id": id, "error": {
                        "code": -32601, "message": "Observatory does not offer this to plug-ins."}})
                };
                if shared.reply(&reply).is_err() {
                    break "It stopped reading the answers to its own requests.";
                }
            }
            (Some("notifications/tools/list_changed"), None) => {
                shared.tools_changed.store(true, Ordering::SeqCst);
            }
            (Some(_), _) => {} // other notifications (progress, logging) are not used
            (None, Some(id)) => {
                let waiting = id.as_u64().and_then(|id| lock(&shared.waiting).remove(&id));
                // No one waits for it: a late answer, thrown away.
                if let Some(waiting) = waiting {
                    let _ = waiting.send(answer_of(&message));
                }
            }
            (None, None) => break NOT_MCP,
        }
    };
    shared.end(why);
}

fn answer_of(message: &Value) -> Answer {
    if let Some(error) = message.get("error").filter(|e| !e.is_null()) {
        return Err(error["message"]
            .as_str()
            .unwrap_or("The plug-in gave no reason.")
            .to_owned());
    }
    Ok(message["result"].clone())
}

fn stderr_loop(stderr: impl Read, shared: &Shared) {
    let mut reader = BufReader::new(stderr);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        // Cut into pieces, so a program that never ends its line can't fill the memory.
        match (&mut reader).take(8 * 1024).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let mut kept = lock(&shared.stderr);
        if kept.len() < STDERR_LINES {
            let line = super::config::clean_text(&String::from_utf8_lossy(&buf));
            if !line.is_empty() {
                kept.push(line.chars().take(STDERR_LINE).collect());
            }
        }
    }
}
