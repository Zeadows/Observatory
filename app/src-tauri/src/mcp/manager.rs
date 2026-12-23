//! Running plug-ins (D20 section 3): started when a reply first needs one, one process for all
//! chats, stopped when idle, on error, when switched off and at exit.
//!
//! The only facts trusted here are the stored entry and the file hashes. The plug-in's own
//! tool list is compared with what you set up ([`reconcile`]): a tool you have not seen starts
//! off, and one whose definition changed is switched off again.

use super::client::{Connection, Fail};
use super::config::{self, Pinned, Server, Tool, ToolSetting};
use super::launch::{self, StartError};
use super::offer::{self, MAX_DEFINITION};
use super::seal::SealKey;
use crate::applog::{self, Logger, redact::redact_secrets};
use crate::events::{EventKind, EventLog};
use observatory_chats::{Settings, SettingsStore};
use observatory_ollama::CancelToken;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError, Weak};
use std::time::{Duration, Instant};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How long things may take. Tests shorten them.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Starting, the opening exchange and the tool list together.
    pub handshake: Duration,
    /// After Stop or a timeout: how long a plug-in has to react before it is ended.
    pub grace: Duration,
    /// Unused for this long, a plug-in is stopped.
    pub idle: Duration,
    /// How often a running plug-in is looked at.
    pub tick: Duration,
    /// Tests: a shorter time for every call than the setting allows.
    #[cfg(test)]
    pub call: Option<Duration>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            handshake: Duration::from_secs(10),
            grace: Duration::from_secs(2),
            idle: Duration::from_secs(10 * 60),
            tick: Duration::from_secs(1),
            #[cfg(test)]
            call: None,
        }
    }
}

/// One tool as the running plug-in described it. All of it is untrusted.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub name: String,
    /// The start of its description, for the setup page.
    pub description: String,
    /// The definition as sent; null when it can't be sent (too big or nested too deep).
    pub definition: Value,
    /// How long its description is, when the model gets only the start.
    pub cut: Option<usize>,
    pub fingerprint: String,
    pub says_changes: bool,
    pub says_network: bool,
    /// The length of its definition as sent; over [`MAX_DEFINITION`] when it can't be.
    pub chars: usize,
}

/// Judges a plug-in's tool list. A tool that can't be used safely (no name, a name that is too
/// long or can't be shown, no object input) is left out; two tools with one name, or
/// with one name for the model, end the plug-in, because it would be unclear which one you switched on.
pub(super) fn read_tools(server: &str, raw: &[Value]) -> Result<Vec<Listed>, String> {
    let mut out: Vec<Listed> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for tool in raw {
        let Some(name) = tool["name"].as_str().filter(|n| config::valid_tool_name(n)) else {
            continue;
        };
        if !tool["inputSchema"].is_object() {
            continue;
        }
        if !seen.insert(name) {
            return Err(format!(
                "It lists two tools called {}, so it can’t be used.",
                config::clean_text(name)
            ));
        }
        let wire = config::wire_name(server, name);
        if let Some(other) = out
            .iter()
            .find(|l| config::wire_name(server, &l.name) == wire)
        {
            return Err(format!(
                "Its tools {} and {} would have the same name for the model, so it can’t be used.",
                config::clean_text(&other.name),
                config::clean_text(name)
            ));
        }
        let hints = &tool["annotations"];
        // The whole definition counts, whatever is shown of it.
        let definition = json!([
            name,
            tool["title"],
            tool["description"],
            tool["inputSchema"],
            hints
        ])
        .to_string();
        let description = tool["description"].as_str().unwrap_or_default();
        // One nested deeper would make the chat it is recorded in unreadable. Neither it nor an
        // oversized one is kept.
        let (sent, cut) = if offer::too_deep(&tool["inputSchema"]) {
            (Value::Null, None)
        } else {
            offer::definition(server, name, description, &tool["inputSchema"])
        };
        let chars = if sent.is_null() {
            MAX_DEFINITION + 1
        } else {
            sent.to_string().len()
        };
        out.push(Listed {
            name: name.to_owned(),
            chars,
            description: config::kept_description(description),
            definition: if chars > MAX_DEFINITION {
                Value::Null
            } else {
                sent
            },
            cut,
            fingerprint: Sha256::digest(definition.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            says_changes: hints["readOnlyHint"] == json!(false)
                || hints["destructiveHint"] == json!(true),
            says_network: hints["openWorldHint"] == json!(true),
        });
    }
    Ok(out)
}

/// The stored tools brought in line with what the plug-in lists now: a new one starts off, a
/// changed one is switched off and marked, one that is gone is forgotten.
pub(super) fn reconcile(
    stored: &BTreeMap<String, Tool>,
    listed: &[Listed],
) -> BTreeMap<String, Tool> {
    listed
        .iter()
        .map(|l| {
            let tool = match stored.get(&l.name) {
                Some(t) if t.fingerprint == l.fingerprint => t.clone(),
                Some(t) => Tool {
                    setting: ToolSetting::Off,
                    kind: t.kind,
                    changed: t.changed || t.setting != ToolSetting::Off,
                    ..Tool::default()
                },
                None => Tool::default(),
            };
            let tool = Tool {
                fingerprint: l.fingerprint.clone(),
                description: l.description.clone(),
                says_changes: l.says_changes,
                says_network: l.says_network,
                chars: l.chars,
                ..tool
            };
            (l.name.clone(), tool)
        })
        .collect()
}

/// A plug-in that is running.
pub struct Live {
    conn: Connection,
    /// The entry it was started from.
    launched: Server,
    tools: Mutex<Vec<Listed>>,
    calls: AtomicUsize,
    last_used: Mutex<Instant>,
}

impl Live {
    pub fn tools(&self) -> Vec<Listed> {
        lock(&self.tools).clone()
    }

    fn touch(&self) {
        *lock(&self.last_used) = Instant::now();
    }

    #[cfg(test)]
    pub fn pid(&self) -> u32 {
        self.conn.pid()
    }
}

/// Counts a call while it runs, so an idle stop never ends it.
struct Busy<'a>(&'a Live);

impl<'a> Busy<'a> {
    fn new(live: &'a Live) -> Self {
        live.calls.fetch_add(1, Ordering::SeqCst);
        Self(live)
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.touch();
        self.0.calls.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Clone, Default)]
enum State {
    #[default]
    Stopped,
    Starting,
    Running(Arc<Live>),
    Failed(String),
}

#[derive(Default)]
struct Slot {
    /// Held by whoever is starting it, so it is only ever started once at a time.
    starting: Mutex<()>,
    state: Mutex<State>,
    /// Raised by every stop: a start under way notices and gives up.
    stops: AtomicU64,
}

impl Slot {
    fn live(&self) -> Option<Arc<Live>> {
        match &*lock(&self.state) {
            State::Running(live) => Some(Arc::clone(live)),
            _ => None,
        }
    }

    fn set(&self, state: State) {
        *lock(&self.state) = state;
    }

    /// Takes `live` out if it is still the one running, leaving `next`.
    fn retire(&self, live: &Arc<Live>, next: State) -> bool {
        let mut state = lock(&self.state);
        let current = matches!(&*state, State::Running(l) if Arc::ptr_eq(l, live));
        if current {
            *state = next;
        }
        current
    }
}

/// How a call ended, for the record and the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    /// The tool (or the plug-in) answered with an error.
    Error,
    Timeout,
    Cancelled,
    /// It did not react to Stop or the timeout, so the plug-in was ended.
    Killed,
    /// It could not be started, or ended during the call.
    Failed,
}

impl Outcome {
    pub fn id(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Error => "error",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::Killed => "killed",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Called {
    pub outcome: Outcome,
    /// The plug-in's own text (untrusted), or the app's words when there is none.
    pub text: String,
    /// The text came from the plug-in, so it counts as outside content.
    pub outside: bool,
    /// The size of the whole result text, before it is cut.
    pub bytes: usize,
    pub took: Duration,
}

impl Called {
    /// The plug-in did not start. The reason can quote the program's own error output.
    pub fn not_started(why: &str) -> Self {
        let text = format!("The plug-in could not be started. {why}");
        Self {
            outcome: Outcome::Failed,
            bytes: text.len(),
            text,
            outside: true,
            took: Duration::ZERO,
        }
    }
}

/// One tool a reply was offered, pinned to the definition it was offered with.
#[derive(Clone, Debug, PartialEq)]
pub struct Target<'a> {
    pub server: &'a str,
    pub tool: &'a str,
    pub fingerprint: &'a str,
}

pub struct Manager {
    me: Weak<Self>,
    settings: Arc<SettingsStore>,
    /// `<data>/plugins`: one folder for each plug-in.
    root: PathBuf,
    key: SealKey,
    log: Mutex<Option<Arc<Logger>>>,
    events: Mutex<Option<Arc<EventLog>>>,
    limits: Mutex<Limits>,
    slots: Mutex<HashMap<String, Arc<Slot>>>,
    /// Program and script paths chosen in the file window this session.
    picked: Mutex<Vec<String>>,
    closing: AtomicBool,
}

impl Manager {
    pub fn new(settings: Arc<SettingsStore>, root: PathBuf, key: PathBuf) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            settings,
            root,
            key: SealKey::new(key),
            log: Mutex::default(),
            events: Mutex::default(),
            limits: Mutex::default(),
            slots: Mutex::default(),
            picked: Mutex::default(),
            closing: AtomicBool::new(false),
        })
    }

    pub fn set_log(&self, log: Arc<Logger>) {
        *lock(&self.log) = Some(log);
    }

    pub fn set_events(&self, events: Arc<EventLog>) {
        *lock(&self.events) = Some(events);
    }

    #[cfg(test)]
    pub fn set_limits(&self, limits: Limits) {
        *lock(&self.limits) = limits;
    }

    /// What the stored entries are sealed with.
    pub fn key(&self) -> &SealKey {
        &self.key
    }

    pub fn settings(&self) -> &SettingsStore {
        &self.settings
    }

    /// One plug-in's own folder.
    pub fn folder(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    pub fn remember_pick(&self, path: &str) {
        lock(&self.picked).push(path.to_owned());
    }

    pub fn was_picked(&self, path: &str) -> bool {
        lock(&self.picked).iter().any(|p| p == path)
    }

    /// Deletes a removed plug-in's own folder. An error is a note for you: the plug-in is gone.
    pub fn remove_folder(&self, id: &str) -> Result<(), String> {
        let folder = self.folder(id);
        let left = |why: String| {
            format!(
                "The plug-in was removed, but its folder could not be deleted ({why}): {}",
                folder.display()
            )
        };
        if !config::valid_id(id)
            || !crate::dev::checkpoints::check_store_dir(&self.root, "plug-ins")?
        {
            return Ok(());
        }
        match std::fs::symlink_metadata(&folder) {
            Ok(m) if crate::win_fs::is_link(&m) => Err(left("it is a link".to_owned())),
            Ok(_) => std::fs::remove_dir_all(&folder).map_err(|e| left(e.to_string())),
            Err(_) => Ok(()),
        }
    }

    fn limits(&self) -> Limits {
        *lock(&self.limits)
    }

    fn slot(&self, id: &str) -> Arc<Slot> {
        Arc::clone(lock(&self.slots).entry(id.to_owned()).or_default())
    }

    fn event(&self, kind: EventKind, text: String) {
        if let Some(events) = lock(&self.events).as_ref() {
            events.record(kind, text);
        }
    }

    /// A start, a stop or a failure: ids, a pid, the program's folder as the log shows
    /// folders, and the free-text rules for the reason.
    fn note(&self, what: &'static str, server: &Server, pid: Option<u32>, why: &str) {
        let name = &server.name;
        self.event(
            EventKind::McpServer,
            match what {
                "started" => format!("Plug-in started: {name}"),
                "stopped" => format!("Plug-in stopped: {name}"),
                "changed" => format!("Plug-in switched off because a file changed: {name}"),
                _ => format!("Plug-in failed: {name}"),
            },
        );
        let Some(log) = lock(&self.log).clone() else {
            return;
        };
        let mut fields: Vec<(&str, applog::Value)> = vec![
            ("id", server.id.as_str().into()),
            (
                "pid",
                pid.map_or_else(|| "-".to_owned(), |p| p.to_string()).into(),
            ),
            ("path", applog::path(Path::new(&server.program.path))),
        ];
        if !why.is_empty() {
            fields.push(("why", applog::text(why)));
        }
        if matches!(what, "failed" | "changed") {
            log.warn("mcp", what, &fields);
        } else {
            log.info("mcp", what, &fields);
        }
    }

    /// One log line and one event for a call that was decided: never its arguments or result.
    pub fn note_call(
        &self,
        server_id: &str,
        server_name: &str,
        tool: &str,
        decision: &str,
        called: Option<&Called>,
    ) {
        let outcome = called.map_or("notRun", |c| c.outcome.id());
        let tool = config::clean_text(tool);
        self.event(
            EventKind::McpCall,
            format!("Plug-in tool {tool} ({server_name}): {decision}, {outcome}"),
        );
        if let Some(log) = lock(&self.log).clone() {
            log.info(
                "mcp",
                "call",
                &[
                    ("id", server_id.into()),
                    ("tool", tool.into()),
                    ("decision", decision.into()),
                    ("ms", called.map_or(0, |c| c.took.as_millis()).into()),
                    ("bytes", called.map_or(0, |c| c.bytes).into()),
                    ("outcome", outcome.into()),
                ],
            );
        }
    }

    /// The running plug-in, started first when needed. The files are checked before every
    /// start; one that changed switches the plug-in off.
    pub fn ensure(&self, id: &str, cancel: &CancelToken) -> Result<Arc<Live>, String> {
        let slot = self.slot(id);
        let _starting = loop {
            match slot.starting.try_lock() {
                Ok(guard) => break guard,
                Err(TryLockError::Poisoned(p)) => break p.into_inner(),
                Err(TryLockError::WouldBlock) => {
                    if cancel.is_cancelled() {
                        return Err(StartError::Stopped.text());
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
        };
        let stops = slot.stops.load(Ordering::SeqCst);
        let stopped = || {
            cancel.is_cancelled()
                || self.closing.load(Ordering::SeqCst)
                || slot.stops.load(Ordering::SeqCst) != stops
        };
        let server = self.enabled(id)?;
        if let Some(live) = slot.live() {
            let same = live.launched.same_launch(&server)
                && live.launched.program == server.program
                && live.launched.script == server.script;
            if same && live.conn.gone().is_none() {
                live.touch();
                if live.conn.take_tools_changed() {
                    self.relist(&slot, &live, &stopped)?;
                }
                return Ok(live);
            }
            self.end(&slot, &live, State::Stopped, "It is started again.");
        }
        if stopped() {
            return Err(StartError::Stopped.text());
        }
        slot.set(State::Starting);
        match self.start(&server, &stopped) {
            Ok(live) => {
                let live = Arc::new(live);
                slot.set(State::Running(Arc::clone(&live)));
                self.note("started", &server, Some(live.conn.pid()), "");
                // Switched off, removed or edited while it was starting.
                if stopped() || self.enabled(id).is_err() {
                    self.end(&slot, &live, State::Stopped, "It was switched off.");
                    return Err(StartError::Stopped.text());
                }
                self.watch(&slot, &live);
                Ok(live)
            }
            Err(e) => {
                let text = e.text();
                match &e {
                    StartError::Stopped => slot.set(State::Stopped),
                    StartError::Changed(found) => {
                        self.switch_off(id, found);
                        slot.set(State::Failed(text.clone()));
                        self.note("changed", &server, None, "");
                    }
                    StartError::Failed(_) => {
                        slot.set(State::Failed(text.clone()));
                        self.note("failed", &server, None, &text);
                    }
                }
                Err(text)
            }
        }
    }

    fn enabled(&self, id: &str) -> Result<Server, String> {
        let settings = self.settings.get().map_err(|e| e.to_string())?;
        config::find(&settings, &self.key, id)
            .filter(|s| s.enabled)
            .ok_or_else(|| "This plug-in is switched off or was removed.".to_owned())
    }

    /// A file changed: off until you confirm the new one (both hashes are then shown).
    fn switch_off(&self, id: &str, found: &Pinned) {
        let _ = self.settings.update(|s| {
            config::change(s, &self.key, id, |server| {
                server.enabled = false;
                server.changed_file = Some(found.clone());
            });
        });
    }

    fn start(&self, server: &Server, stopped: &dyn Fn() -> bool) -> Result<Live, StartError> {
        let (tree, files) = launch::start(server, &self.root)?;
        let until = Instant::now() + self.limits().handshake;
        let conn = Connection::new(tree).map_err(StartError::Failed)?;
        let left = || until.saturating_duration_since(Instant::now());
        let listed = conn
            .initialize(left(), stopped)
            .and_then(|()| conn.list_tools(left(), stopped))
            .and_then(|raw| read_tools(&server.id, &raw).map_err(Fail::Gone));
        // An interpreter has read its script by now.
        drop(files);
        let tools = match listed {
            Ok(tools) => tools,
            Err(Fail::Cancelled) => {
                conn.close(Duration::ZERO, "stopped");
                return Err(StartError::Stopped);
            }
            Err(fail) => {
                // Its error output usually says why; give it a moment to arrive.
                std::thread::sleep(Duration::from_millis(100));
                let errors = conn.first_errors();
                conn.close(Duration::ZERO, "failed to start");
                let mut why = match fail {
                    Fail::Error(e) => format!("It refused the connection: {}.", short(&e)),
                    Fail::Gone(why) => why,
                    _ => format!(
                        "It did not answer within {} seconds of starting.",
                        self.limits().handshake.as_secs().max(1)
                    ),
                };
                if !errors.is_empty() {
                    why.push_str(" It reported: ");
                    why.push_str(&redact_secrets(&errors.join(" / ")));
                }
                return Err(StartError::Failed(why));
            }
        };
        let live = Live {
            conn,
            launched: server.clone(),
            tools: Mutex::new(Vec::new()),
            calls: AtomicUsize::new(0),
            last_used: Mutex::new(Instant::now()),
        };
        if let Err(why) = self.store_tools(server, &tools) {
            live.conn.close(Duration::ZERO, &why);
            return Err(StartError::Failed(why));
        }
        *lock(&live.tools) = tools;
        Ok(live)
    }

    /// Brings the stored tools in line with `listed`; writes only when something differs.
    fn store_tools(&self, server: &Server, listed: &[Listed]) -> Result<(), String> {
        let differs = |s: &Settings| {
            config::find(s, &self.key, &server.id)
                .is_some_and(|s| reconcile(&s.tools, listed) != s.tools)
        };
        if differs(&self.settings.get().map_err(|e| e.to_string())?) {
            self.settings
                .update(|s| {
                    config::change(s, &self.key, &server.id, |s| {
                        s.tools = reconcile(&s.tools, listed)
                    });
                })
                .map_err(|e| format!("Its tool list could not be saved: {e}"))?;
        }
        Ok(())
    }

    /// The plug-in said its tools changed: read them again before anything else is called.
    fn relist(
        &self,
        slot: &Slot,
        live: &Arc<Live>,
        stopped: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let (tools, why) = match live
            .conn
            .list_tools(self.limits().handshake, stopped)
            .and_then(|raw| read_tools(&live.launched.id, &raw).map_err(Fail::Gone))
        {
            Ok(tools) => match self.store_tools(&live.launched, &tools) {
                Ok(()) => (Some(tools), String::new()),
                Err(why) => (None, why),
            },
            Err(Fail::Gone(why)) => (None, why),
            Err(_) => (
                None,
                "It could not list its tools again, so it was stopped.".to_owned(),
            ),
        };
        let Some(tools) = tools else {
            self.fail(slot, live, &why);
            return Err(why);
        };
        *lock(&live.tools) = tools;
        Ok(())
    }

    /// Runs one tool. The caller has had it decided; here the plug-in is started if needed and
    /// the tool must still be the one that was offered.
    pub fn call(&self, target: &Target, args: &Value, cancel: &CancelToken) -> Called {
        let started = Instant::now();
        let done = |outcome, text: String, outside| Called {
            outcome,
            bytes: text.len(),
            text,
            outside,
            took: started.elapsed(),
        };
        let live = match self.ensure(target.server, cancel) {
            Ok(live) => live,
            Err(_) if cancel.is_cancelled() => {
                return done(Outcome::Cancelled, STOPPED.to_owned(), false);
            }
            Err(why) => return Called::not_started(&why),
        };
        let current = lock(&live.tools)
            .iter()
            .any(|t| t.name == target.tool && t.fingerprint == target.fingerprint);
        if !current {
            return done(
                Outcome::Failed,
                "The plug-in changed this tool since it was offered, so it was not run. The user has to look at it first.".to_owned(),
                false,
            );
        }
        let _busy = Busy::new(&live);
        let slot = self.slot(target.server);
        let timeout = Duration::from_secs(
            self.enabled(target.server)
                .map_or(config::DEFAULT_TIMEOUT, |s| s.timeout_secs),
        );
        #[cfg(test)]
        let timeout = self.limits().call.unwrap_or(timeout);
        let (answer, stuck) = live.conn.request(
            "tools/call",
            json!({"name": target.tool, "arguments": args}),
            timeout,
            self.limits().grace,
            &|| cancel.is_cancelled(),
        );
        if stuck {
            self.fail(
                &slot,
                &live,
                "It did not react when it was asked to stop, so it was ended.",
            );
        }
        let or_killed = |outcome| if stuck { Outcome::Killed } else { outcome };
        match answer {
            Ok(result) => {
                let failed = result["isError"] == json!(true);
                done(
                    if failed { Outcome::Error } else { Outcome::Ok },
                    result_text(&result),
                    true,
                )
            }
            Err(Fail::Error(e)) => done(Outcome::Error, format!("Error: {e}"), true),
            Err(Fail::Cancelled) => done(or_killed(Outcome::Cancelled), STOPPED.to_owned(), false),
            Err(Fail::Timeout) => done(
                or_killed(Outcome::Timeout),
                format!(
                    "The tool did not answer within {} seconds, so it was stopped.",
                    timeout.as_secs().max(1)
                ),
                false,
            ),
            Err(Fail::Gone(why)) => {
                self.fail(&slot, &live, &why);
                done(
                    Outcome::Failed,
                    format!("The plug-in stopped during the call. {why}"),
                    false,
                )
            }
        }
    }

    /// Ends a plug-in that broke; it is started again when it is next needed.
    fn fail(&self, slot: &Slot, live: &Arc<Live>, why: &str) {
        if slot.retire(live, State::Failed(why.to_owned())) {
            live.conn.close(Duration::ZERO, why);
            self.note("failed", &live.launched, Some(live.conn.pid()), why);
        }
    }

    fn end(&self, slot: &Slot, live: &Arc<Live>, next: State, why: &str) {
        if slot.retire(live, next) {
            live.conn.close(self.limits().grace, why);
            self.note("stopped", &live.launched, Some(live.conn.pid()), why);
        }
    }

    /// Looks after one running plug-in: notices when it ends by itself, and stops it when idle.
    fn watch(&self, slot: &Arc<Slot>, live: &Arc<Live>) {
        let (me, slot, live) = (self.me.clone(), Arc::downgrade(slot), Arc::downgrade(live));
        let idle = |live: &Live, limits: &Limits| {
            live.calls.load(Ordering::SeqCst) == 0 && lock(&live.last_used).elapsed() >= limits.idle
        };
        let _ = std::thread::Builder::new()
            .name("plugin-watch".to_owned())
            .spawn(move || {
                loop {
                    let Some(limits) = me.upgrade().map(|m| m.limits()) else {
                        return;
                    };
                    std::thread::sleep(limits.tick);
                    let (Some(me), Some(slot), Some(live)) =
                        (me.upgrade(), slot.upgrade(), live.upgrade())
                    else {
                        return;
                    };
                    if !slot.live().is_some_and(|l| Arc::ptr_eq(&l, &live)) {
                        return;
                    }
                    if let Some(why) = live.conn.gone() {
                        me.fail(&slot, &live, &why);
                        return;
                    }
                    // Not while someone is just about to use it.
                    if idle(&live, &limits)
                        && let Ok(_starting) = slot.starting.try_lock()
                        && idle(&live, &limits)
                    {
                        me.end(&slot, &live, State::Stopped, "It was not used for a while.");
                        return;
                    }
                }
            });
    }

    /// Stops one plug-in (switched off, edited, removed, or Stop on its card), also when it is
    /// only just starting.
    pub fn stop(&self, id: &str) {
        let slot = self.slot(id);
        slot.stops.fetch_add(1, Ordering::SeqCst);
        if let Some(live) = slot.live() {
            self.end(&slot, &live, State::Stopped, "It was stopped.");
        }
        let mut state = lock(&slot.state);
        if matches!(*state, State::Failed(_)) {
            *state = State::Stopped;
        }
    }

    /// Waits until no start of `id` is under way (after [`Manager::stop`]).
    pub fn settle(&self, id: &str, wait: Duration) -> bool {
        let slot = self.slot(id);
        let until = Instant::now() + wait;
        loop {
            match slot.starting.try_lock() {
                Err(TryLockError::WouldBlock) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(TryLockError::WouldBlock) => return false,
                _ => return true,
            }
        }
    }

    /// At exit: every plug-in's input is closed, all get the same grace, then their process
    /// trees are killed. Nothing starts afterwards. Returns how many were running.
    pub fn stop_all(&self) -> usize {
        self.closing.store(true, Ordering::SeqCst);
        let ids: Vec<String> = lock(&self.slots).keys().cloned().collect();
        let running = ids
            .iter()
            .filter(|id| self.slot(id).live().is_some())
            .count();
        std::thread::scope(|scope| {
            for id in &ids {
                scope.spawn(move || {
                    self.stop(id);
                    self.settle(id, Duration::from_secs(1));
                });
            }
        });
        running
    }

    /// What the setup page shows about one plug-in now.
    pub fn status(&self, id: &str) -> Value {
        let state = lock(&self.slot(id).state).clone();
        match state {
            State::Stopped => json!({"state": "stopped"}),
            State::Starting => json!({"state": "starting"}),
            State::Failed(why) => json!({"state": "failed", "reason": why}),
            State::Running(live) => json!({
                "state": "running",
                "pid": live.conn.pid(),
                "memoryBytes": memory(live.conn.pid()),
                "processes": live.conn.processes(),
            }),
        }
    }
}

const STOPPED: &str = "Stopped by the user.";

/// The first process's memory (its children are counted, not measured).
fn memory(pid: u32) -> Option<u64> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let pid = Pid::from_u32(pid);
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    system.process(pid).map(sysinfo::Process::memory)
}

fn short(text: &str) -> String {
    config::clean_text(text).chars().take(200).collect()
}

/// A result's text parts. Pictures, sound and files a plug-in returns are named, not passed on.
fn result_text(result: &Value) -> String {
    let mut out: Vec<String> = Vec::new();
    for part in result["content"].as_array().into_iter().flatten() {
        match (
            part["type"].as_str(),
            part["text"].as_str().or(part["resource"]["text"].as_str()),
        ) {
            (Some("text" | "resource"), Some(text)) => out.push(text.to_owned()),
            (Some(kind), _) => out.push(format!(
                "[{} left out: only text is passed on]",
                short(kind).chars().take(30).collect::<String>()
            )),
            (None, _) => {}
        }
    }
    if out.iter().all(|t| t.trim().is_empty()) && !result["structuredContent"].is_null() {
        return result["structuredContent"].to_string();
    }
    if out.iter().all(|t| t.trim().is_empty()) {
        return "The tool returned nothing.".to_owned();
    }
    out.join("\n")
}
