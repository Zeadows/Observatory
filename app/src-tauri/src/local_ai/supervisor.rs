//! S8a: the "Local AI" On/Off control's state machine.
//!
//! States: `off`, `starting`, `on`, `stopping`, `failed` (with a reason; On again retries) and
//! `not-installed` (no verified `ollama.exe`). While `on`, the owner says who started Ollama:
//! `observatory` (this run started `ollama serve`) or `outside` (it was already answering,
//! usually Ollama's own tray app).
//!
//! **On** asks Ollama's `/api/version` first: if it answers, nothing is started. Otherwise the
//! verified `ollama.exe` (see `detect.rs`), once its signature has passed the [`Gate`] (S8b,
//! `trust.rs`: signed by Ollama Inc.; refused with the reason otherwise), is started as `ollama serve` in a job object of its
//! own (`observatory_core::child::spawn_tree`: no console window, killed with Observatory if it
//! crashes), with `OLLAMA_HOST=127.0.0.1:11434` so it only ever listens on this PC. Its output
//! goes to a file of its own (`logs/ollama-serve.log`, emptied at each start), never to pipes:
//! a pipe would close with Observatory and could end an Ollama left running at exit. A reader
//! copies that file's warnings and errors (everything with verbose logging) to the app log
//! under the D19 rules. A waiter then asks `/api/version` every [`Timing::poll`] until it
//! answers ([`Timing::health_timeout`]); if the process ends first or the time runs out, the
//! state is `failed` with the reason in plain words.
//!
//! **Who owns it.** `owner: "observatory"` is claimed only when the process Observatory started
//! is still running after the answer (checked again one poll later). If it ended and another
//! Ollama answers on the port, the state is `on` with `owner: "outside"` and a note: that one
//! is never stopped by Observatory.
//!
//! **Off** first unloads every loaded model (`keep_alive: 0`, as Settings › Unload does) so the
//! graphics card's memory is freed, then ends the process tree Observatory started. A process
//! Observatory did not start is never ended: Off then only unloads models and says how to quit
//! Ollama from its tray icon.
//!
//! At exit ([`Supervisor::shutdown`]) the same Off runs for what Observatory started when
//! "Stop local AI when Observatory closes" is on (the default); when it is off, the tree is
//! released and keeps running.

use crate::applog;
use observatory_core::child::{OwnedTree, spawn_tree};
use observatory_ollama::OllamaClient;
use serde::Serialize;
use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How a start is made: the verified program, its arguments and the variables set for it.
#[derive(Clone, Debug)]
pub struct LaunchSpec {
    pub exe: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    /// The file its output goes to (emptied at each start); `None` discards it.
    pub output: Option<PathBuf>,
}

impl LaunchSpec {
    /// `ollama serve`, listening on loopback only, with Ollama's cloud features (remote
    /// inference and web search) switched off: Observatory is local-only.
    pub fn ollama_serve(exe: PathBuf) -> Self {
        Self {
            exe,
            args: vec!["serve".into()],
            env: vec![
                ("OLLAMA_HOST".into(), "127.0.0.1:11434".into()),
                ("OLLAMA_NO_CLOUD".into(), "1".into()),
            ],
            output: None,
        }
    }

    /// The same, with its output going to `output`.
    pub fn with_output(mut self, output: Option<PathBuf>) -> Self {
        self.output = output;
        self
    }

    /// Fit can select this fixed preset. No setting supplies environment names or values.
    pub fn with_pc_fit(mut self, enabled: bool) -> Self {
        if enabled {
            self.env
                .extend(PC_FIT_ENV.map(|(key, value)| (key.into(), value.into())));
        }
        self
    }
}

pub(crate) const PC_FIT_CACHE_TYPE: &str = "q8_0";
const PC_FIT_ENV: [(&str, &str); 4] = [
    ("OLLAMA_FLASH_ATTENTION", "1"),
    ("OLLAMA_KV_CACHE_TYPE", PC_FIT_CACHE_TYPE),
    ("OLLAMA_MAX_LOADED_MODELS", "1"),
    ("OLLAMA_KEEP_ALIVE", "2m"),
];

/// Where a start comes from.
pub enum Launch {
    /// Finds the program each time On is pressed (it may have been installed meanwhile).
    Find(Box<dyn Fn() -> Option<LaunchSpec> + Send + Sync>),
    /// Starting is turned off (the self-tests), with the reason shown.
    Disabled(&'static str),
}

/// S8b: the last check before a start: `(program, the program opened with
/// `signature::open_locked`)` → `Ok(())` to start it, or the reason it is refused (shown as the
/// `failed` state's reason). The handle stays open until the program has started, so the file
/// that was checked is the file that runs.
pub type Gate = Box<dyn Fn(&Path, &File) -> Result<(), String> + Send + Sync>;

/// Time limits.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// How long a start may take before it counts as failed.
    pub health_timeout: Duration,
    /// How often a start asks `/api/version`.
    pub poll: Duration,
    /// How long Off waits for the process to end.
    pub stop_wait: Duration,
    /// How long unloading one model may take.
    pub unload_timeout: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            health_timeout: Duration::from_secs(30),
            poll: Duration::from_millis(250),
            stop_wait: Duration::from_secs(5),
            unload_timeout: Duration::from_secs(10),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Off,
    Starting,
    On,
    Stopping,
    Failed,
    NotInstalled,
}

impl Phase {
    fn id(self) -> &'static str {
        match self {
            Phase::Off => "off",
            Phase::Starting => "starting",
            Phase::On => "on",
            Phase::Stopping => "stopping",
            Phase::Failed => "failed",
            Phase::NotInstalled => "not-installed",
        }
    }
}

/// What the page shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    /// `off`, `starting`, `on`, `stopping`, `failed` or `not-installed`.
    pub state: &'static str,
    /// While on: `observatory` or `outside`.
    pub owner: Option<&'static str>,
    /// The cache type Observatory supplied when it started the running server, if set.
    #[serde(rename = "cacheType")]
    pub cache_type: Option<&'static str>,
    /// Ollama's version, when it answered.
    pub version: Option<String>,
    /// Why it failed (plain words), when it did.
    pub reason: Option<String>,
    /// What the last Off did, for example that Ollama keeps running because it was started
    /// outside Observatory.
    pub note: Option<String>,
    /// How many models the last Off unloaded.
    pub unloaded: usize,
}

struct Inner {
    phase: Phase,
    tree: Option<OwnedTree>,
    pc_fit: bool,
    /// Set to end the reader of the running tree's output file.
    tail_stop: Option<Arc<AtomicBool>>,
    reason: Option<String>,
    note: Option<String>,
    version: Option<String>,
    unloaded: usize,
    /// Bumped by every start and stop, so a waiter from an earlier start never overwrites a
    /// later state.
    epoch: u64,
    /// The last status told to the change hook, so each change is told once.
    announced: Option<Status>,
}

pub type OnChange = Box<dyn Fn(&Status) + Send + Sync>;

pub struct Supervisor {
    client: OllamaClient,
    launch: Launch,
    timing: Timing,
    inner: Mutex<Inner>,
    on_change: OnChange,
    gate: Gate,
}

const OUTSIDE_STARTED_NOTE: &str = "Another Ollama was already answering on its port, so Observatory's own start ended. That Ollama was started outside Observatory, so Off only unloads its models.";
#[cfg(not(target_os = "linux"))]
const OUTSIDE_NOTE: &str = "Models were unloaded to free memory. Ollama was started outside Observatory, so it keeps running: to quit it, right-click the Ollama icon in the notification area (beside the clock) and choose Quit Ollama.";
/// S9: on Linux an Ollama started outside is usually the `ollama` system service that its
/// installer sets up. Observatory never stops it (that needs the owner's password); it says how.
#[cfg(target_os = "linux")]
const OUTSIDE_NOTE: &str = "Models were unloaded to free memory. Ollama was started outside Observatory (usually as a system service), so it keeps running. To stop it, run this in a terminal: systemctl stop ollama (it may ask for your password). Observatory never runs it for you.";
/// The plain name of the program file in messages.
const EXE_NAME: &str = super::detect::EXE;
#[cfg(not(target_os = "linux"))]
const START_FAILED_HINT: &str = "Windows could not start Ollama";
#[cfg(not(target_os = "linux"))]
const START_FAILED_TRY: &str = "Try again, or start Ollama from the Start menu.";
#[cfg(target_os = "linux")]
const START_FAILED_HINT: &str = "Linux could not start Ollama";
#[cfg(target_os = "linux")]
const START_FAILED_TRY: &str = "Try again, or start it yourself in a terminal with: ollama serve";
const STOPPED_NOTE: &str =
    "Local AI is off: models were unloaded and the Ollama that Observatory started was stopped.";
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
pub const NOT_INSTALLED: &str =
    "Ollama isn't installed (or Observatory can't find it), so Local AI can't start.";

/// S9, Linux: the start runs the open, checked file itself, which works only for a compiled
/// program (an ELF file); a script would be read again by its interpreter through its path.
/// So a file that doesn't start with the ELF mark is refused before anything is started.
#[cfg(target_os = "linux")]
fn require_program_file(exe: &std::path::Path, file: &File) -> Result<(), String> {
    use std::os::unix::fs::FileExt;
    let mut head = [0u8; 4];
    let mut got = 0;
    while got < head.len() {
        match file.read_at(&mut head[got..], got as u64) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                return Err(format!(
                    "Observatory could not read {EXE_NAME} to check it: {e}. Try again."
                ));
            }
        }
    }
    if got == head.len() && head == *b"\x7fELF" {
        return Ok(());
    }
    Err(format!(
        "{} is not a compiled program (it may be a script that starts Ollama), so Observatory won't start it: it only starts Ollama's own program. Reinstall Ollama, or start it yourself in a terminal with: ollama serve",
        exe.display()
    ))
}

fn lock(m: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One output line of `ollama serve`, for the log: warnings and errors always, everything only
/// with verbose logging. Cut to 300 characters; paths and secrets are cleaned by `applog`.
fn log_output_line(line: &str, verbose: bool) {
    let lower = line.to_ascii_lowercase();
    let notable = lower.contains("level=error")
        || lower.contains("level=warn")
        || lower.starts_with("error")
        || lower.contains("panic");
    if !(notable || verbose) {
        return;
    }
    let cut: String = line.chars().filter(|c| !c.is_control()).take(300).collect();
    applog::event(
        if notable {
            applog::Level::Warn
        } else {
            applog::Level::Info
        },
        "local-ai",
        "ollama output",
        &[("line", applog::text(cut))],
    );
}

/// How often the output file is read for new lines.
const TAIL_EVERY: Duration = Duration::from_millis(500);

/// Creates (or empties) the output file and returns it for the child's stdout and stderr.
fn open_output(path: &Path) -> std::io::Result<(Stdio, Stdio)> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = File::create(path)?;
    Ok((Stdio::from(file.try_clone()?), Stdio::from(file)))
}

/// Reads new lines from the output file into the app log until `stop` is set (one last read
/// then). The child writes the file; this only reads it, so it can end at any time.
fn tail_to_log(path: PathBuf, stop: Arc<AtomicBool>) {
    let verbose = applog::global().is_some_and(|l| l.verbose());
    std::thread::spawn(move || {
        let Ok(mut file) = File::open(&path) else {
            return;
        };
        let mut pos = 0u64;
        let mut pending = Vec::new();
        loop {
            let last = stop.load(Ordering::Acquire);
            let mut chunk = Vec::new();
            if file.seek(SeekFrom::Start(pos)).is_ok() && file.read_to_end(&mut chunk).is_ok() {
                pos += chunk.len() as u64;
                pending.extend_from_slice(&chunk);
                while let Some(i) = pending.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = pending.drain(..=i).collect();
                    log_output_line(String::from_utf8_lossy(&line).trim_end(), verbose);
                }
                // A very long line without an end is logged in parts.
                if pending.len() > 64 * 1024 {
                    log_output_line(&String::from_utf8_lossy(&pending), verbose);
                    pending.clear();
                }
            }
            if last {
                return;
            }
            std::thread::sleep(TAIL_EVERY);
        }
    });
}

/// Takes the tree out of `inner` and ends the reader of its output.
fn take_tree(inner: &mut Inner) -> Option<OwnedTree> {
    if let Some(stop) = inner.tail_stop.take() {
        stop.store(true, Ordering::Release);
    }
    inner.tree.take()
}

impl Supervisor {
    pub fn new(client: OllamaClient, launch: Launch, timing: Timing, on_change: OnChange) -> Self {
        Self {
            client,
            launch,
            timing,
            inner: Mutex::new(Inner {
                phase: Phase::Off,
                tree: None,
                pc_fit: false,
                tail_stop: None,
                reason: None,
                note: None,
                version: None,
                unloaded: 0,
                epoch: 0,
                announced: None,
            }),
            on_change,
            gate: Box::new(|_, _| Ok(())),
        }
    }

    /// S8b: checks each program before it is started (the app's is `trust::check_ollama_exe`).
    /// Without one, every program found is started (the stand-in tests).
    pub fn with_gate(mut self, gate: Gate) -> Self {
        self.gate = gate;
        self
    }

    fn status_of(inner: &Inner) -> Status {
        Status {
            state: inner.phase.id(),
            owner: (inner.phase == Phase::On).then_some(if inner.tree.is_some() {
                "observatory"
            } else {
                "outside"
            }),
            cache_type: (inner.phase == Phase::On && inner.tree.is_some() && inner.pc_fit)
                .then_some(PC_FIT_CACHE_TYPE),
            version: inner.version.clone(),
            reason: inner.reason.clone(),
            note: inner.note.clone(),
            unloaded: inner.unloaded,
        }
    }

    /// The client for "does Ollama answer?": a short limit, so a hung port never holds up the
    /// control.
    fn probe(&self) -> OllamaClient {
        self.client.clone().with_timeout(PROBE_TIMEOUT)
    }

    fn installed(&self) -> bool {
        match &self.launch {
            Launch::Find(find) => find().is_some(),
            Launch::Disabled(_) => true,
        }
    }

    /// The state now, after asking Ollama whether it answers (unless a start or stop is under
    /// way). Calls the change hook when the state changed.
    pub fn status(&self) -> Status {
        // Asked outside the lock: a slow answer must not hold up On or Off.
        let (phase, ours) = {
            let mut inner = lock(&self.inner);
            self.notice_exit(&mut inner);
            (inner.phase, inner.tree.is_some())
        };
        if matches!(phase, Phase::Starting | Phase::Stopping) {
            return self.announce(&mut lock(&self.inner));
        }
        let version = self.probe().version().ok().map(|v| v.unwrap_or_default());
        let installed = version.is_some() || ours || self.installed();
        let mut inner = lock(&self.inner);
        self.notice_exit(&mut inner);
        if matches!(inner.phase, Phase::Starting | Phase::Stopping) {
            return self.announce(&mut inner);
        }
        match version {
            Some(v) => {
                inner.phase = Phase::On;
                inner.version = Some(v).filter(|v| !v.is_empty());
                inner.reason = None;
            }
            None if inner.phase == Phase::Failed => {}
            None if inner.tree.is_some() => {
                // Running, but not answering: say so rather than guess.
                inner.phase = Phase::Failed;
                inner.reason = Some(
                    "Ollama is running but not answering. Turn Local AI off and on again."
                        .to_owned(),
                );
            }
            None => {
                inner.phase = if installed {
                    Phase::Off
                } else {
                    Phase::NotInstalled
                };
                inner.version = None;
            }
        }
        self.announce(&mut inner)
    }

    /// The status now, told to the change hook when it differs from the last one told.
    fn announce(&self, inner: &mut Inner) -> Status {
        let status = Self::status_of(inner);
        if inner.announced.as_ref() != Some(&status) {
            inner.announced = Some(status.clone());
            (self.on_change)(&status);
        }
        status
    }

    /// Notices that the process Observatory started has ended by itself.
    fn notice_exit(&self, inner: &mut Inner) {
        let Some(code) = inner.tree.as_mut().and_then(OwnedTree::exited) else {
            return;
        };
        take_tree(inner);
        // A failed health probe can precede the OS reporting that the process has exited.
        // When that happens the failure still holds the tree and gets the exit reason now.
        if matches!(inner.phase, Phase::On | Phase::Starting | Phase::Failed) {
            inner.phase = Phase::Failed;
            inner.reason = Some(match code {
                Some(c) => format!(
                    "Ollama stopped by itself (exit code {c}). The log file has its last messages."
                ),
                None => "Ollama stopped by itself. The log file has its last messages.".to_owned(),
            });
            applog::event(
                applog::Level::Warn,
                "local-ai",
                "ollama ended by itself",
                &[(
                    "code",
                    code.map_or_else(|| "-".to_owned(), |c| c.to_string())
                        .into(),
                )],
            );
        }
    }

    fn set(&self, inner: &mut MutexGuard<'_, Inner>, phase: Phase) -> Status {
        inner.phase = phase;
        self.announce(inner)
    }

    /// On. Returns at once: `starting` while the waiter runs, `on` when Ollama already
    /// answers, `not-installed` or `failed` when it can't start.
    pub fn start(self: &Arc<Self>) -> Status {
        {
            let mut inner = lock(&self.inner);
            self.notice_exit(&mut inner);
            if matches!(inner.phase, Phase::Starting | Phase::Stopping) {
                return Self::status_of(&inner);
            }
        }
        if let Ok(v) = self.probe().version() {
            let mut inner = lock(&self.inner);
            inner.version = v;
            inner.reason = None;
            inner.note = None;
            return self.set(&mut inner, Phase::On);
        }
        let spec = match &self.launch {
            Launch::Disabled(why) => {
                let mut inner = lock(&self.inner);
                inner.reason = Some((*why).to_owned());
                return self.set(&mut inner, Phase::Failed);
            }
            Launch::Find(find) => find(),
        };
        let mut inner = lock(&self.inner);
        let Some(spec) = spec else {
            inner.reason = Some(NOT_INSTALLED.to_owned());
            return self.set(&mut inner, Phase::NotInstalled);
        };
        if matches!(inner.phase, Phase::Starting | Phase::Stopping) || inner.tree.is_some() {
            return Self::status_of(&inner);
        }
        // S8b: opened so nobody can change it, checked, and held open until it has started.
        let checked = observatory_core::signature::open_locked(&spec.exe)
            .map_err(|e| {
                format!("Observatory could not open {EXE_NAME} to check it: {e}. Try again.")
            })
            .and_then(|file| (self.gate)(&spec.exe, &file).map(|()| file));
        // S9, Linux: only a compiled program can be started through its open file (below), so
        // anything else (a script that starts Ollama, say) is refused here in plain words.
        #[cfg(target_os = "linux")]
        let checked =
            checked.and_then(|file| require_program_file(&spec.exe, &file).map(|()| file));
        let held = match checked {
            Ok(file) => file,
            Err(reason) => {
                inner.reason = Some(reason);
                inner.note = None;
                return self.set(&mut inner, Phase::Failed);
            }
        };
        #[cfg(not(target_os = "linux"))]
        let mut command = Command::new(&spec.exe);
        // S9, Linux: nothing stops a file being replaced while it is open, so the program is
        // started through the open, checked file itself (`/proc/self/fd/N`; the kernel resolves
        // it before closing the descriptor at exec), never by its path again. Ollama is a
        // compiled program, so this works; its own name stays the real path.
        #[cfg(target_os = "linux")]
        let mut command = {
            use std::os::fd::AsRawFd;
            use std::os::unix::process::CommandExt;
            let mut c = Command::new(format!("/proc/self/fd/{}", held.as_raw_fd()));
            c.arg0(&spec.exe);
            c
        };
        command.args(&spec.args).stdin(Stdio::null());
        let output = spec
            .output
            .as_deref()
            .and_then(|path| match open_output(path) {
                Ok((out, err)) => {
                    command.stdout(out).stderr(err);
                    Some(path.to_path_buf())
                }
                Err(e) => {
                    applog::event(
                        applog::Level::Warn,
                        "local-ai",
                        "output file not opened",
                        &[("error", applog::text(&e))],
                    );
                    None
                }
            });
        if output.is_none() {
            command.stdout(Stdio::null()).stderr(Stdio::null());
        }
        for (k, v) in &spec.env {
            command.env(k, v);
        }
        let tree = match spawn_tree(&mut command) {
            Ok(tree) => tree,
            Err(e) => {
                applog::event(
                    applog::Level::Warn,
                    "local-ai",
                    "start failed",
                    &[("error", applog::text(&e))],
                );
                inner.reason = Some(format!("{START_FAILED_HINT}: {e}. {START_FAILED_TRY}"));
                return self.set(&mut inner, Phase::Failed);
            }
        };
        inner.pc_fit = PC_FIT_ENV
            .iter()
            .all(|(key, value)| spec.env.iter().any(|(k, v)| k == *key && v == *value));
        // The child holds its own handles to the file; ours were closed by `Command`.
        drop(command);
        // Started: the program's image is mapped, so it can no longer be swapped.
        drop(held);
        if let Some(path) = output {
            let stop = Arc::new(AtomicBool::new(false));
            tail_to_log(path, Arc::clone(&stop));
            inner.tail_stop = Some(stop);
        }
        applog::event(
            applog::Level::Info,
            "local-ai",
            "starting ollama",
            &[("exe", applog::path(&spec.exe)), ("pid", tree.id().into())],
        );
        inner.tree = Some(tree);
        inner.epoch += 1;
        inner.reason = None;
        inner.note = None;
        inner.unloaded = 0;
        let epoch = inner.epoch;
        let status = self.set(&mut inner, Phase::Starting);
        drop(inner);
        let me = Arc::clone(self);
        std::thread::spawn(move || me.wait_for_health(epoch));
        status
    }

    /// The waiter: asks `/api/version` until it answers, the process ends or time runs out.
    fn wait_for_health(&self, epoch: u64) {
        let deadline = Instant::now() + self.timing.health_timeout;
        loop {
            {
                let mut inner = lock(&self.inner);
                if inner.epoch != epoch || inner.phase != Phase::Starting {
                    return; // stopped or restarted meanwhile
                }
                let ended = inner.tree.as_mut().is_some_and(|t| t.exited().is_some());
                if ended {
                    // Ours ended. Another Ollama may have taken the port meanwhile: asked while
                    // the state still says starting, so nobody sees a failure that isn't one.
                    drop(inner);
                    if self.outside_answers(epoch) {
                        return;
                    }
                    inner = lock(&self.inner);
                    if inner.epoch != epoch || inner.phase != Phase::Starting {
                        return;
                    }
                }
                self.notice_exit(&mut inner);
                if inner.phase == Phase::Failed {
                    inner.reason = Some(match inner.reason.take() {
                        Some(r) => r.replace("stopped by itself", "stopped while starting"),
                        None => "Ollama stopped while starting.".to_owned(),
                    });
                    self.announce(&mut inner);
                    return;
                }
            }
            if let Ok(v) = self.probe().version() {
                // Claimed as ours only if our process is still running a moment after the
                // answer: one that is failing to take the port ends quickly.
                std::thread::sleep(self.timing.poll);
                let mut inner = lock(&self.inner);
                if inner.epoch != epoch || inner.phase != Phase::Starting {
                    return;
                }
                let ours = inner.tree.as_mut().is_some_and(|t| t.exited().is_none());
                if !ours {
                    drop(inner);
                    if !self.outside_answers(epoch) {
                        // Neither ours nor anyone else's: the next pass reports why.
                        std::thread::sleep(self.timing.poll);
                    }
                    if lock(&self.inner).phase != Phase::Starting {
                        return;
                    }
                    continue;
                }
                inner.version = v;
                applog::event(applog::Level::Info, "local-ai", "ollama answered", &[]);
                self.set(&mut inner, Phase::On);
                return;
            }
            if Instant::now() >= deadline {
                let mut inner = lock(&self.inner);
                if inner.epoch != epoch || inner.phase != Phase::Starting {
                    return;
                }
                if let Some(mut tree) = take_tree(&mut inner) {
                    tree.terminate(self.timing.stop_wait);
                }
                let secs = self.timing.health_timeout.as_secs();
                inner.reason = Some(format!(
                    "Ollama did not answer within {secs} seconds, so it was stopped again. Another program may be using its port (11434); the log file has Ollama's messages."
                ));
                applog::event(applog::Level::Warn, "local-ai", "start timed out", &[]);
                self.set(&mut inner, Phase::Failed);
                return;
            }
            std::thread::sleep(self.timing.poll);
        }
    }

    /// After Observatory's own start ended: if another Ollama answers now, the state is `on`,
    /// owned outside, with a note (and the start's process is gone). Returns whether it did.
    fn outside_answers(&self, epoch: u64) -> bool {
        let Ok(v) = self.probe().version() else {
            return false;
        };
        let mut inner = lock(&self.inner);
        if inner.epoch != epoch {
            return true; // stopped or restarted meanwhile: nothing more to do here
        }
        if let Some(mut tree) = take_tree(&mut inner) {
            tree.terminate(self.timing.stop_wait);
        }
        inner.version = v;
        inner.reason = None;
        inner.note = Some(OUTSIDE_STARTED_NOTE.to_owned());
        applog::event(
            applog::Level::Info,
            "local-ai",
            "another ollama answered; own start ended",
            &[],
        );
        self.set(&mut inner, Phase::On);
        true
    }

    /// Unloads every model Ollama has loaded. Returns how many were unloaded.
    fn unload_all(&self) -> usize {
        let client = self.client.clone().with_timeout(self.timing.unload_timeout);
        let Ok(loaded) = client.loaded_models() else {
            return 0;
        };
        loaded
            .iter()
            .filter(|m| client.unload_model(&m.name).is_ok())
            .count()
    }

    /// Off. Blocks until models are unloaded and what Observatory started has ended.
    pub fn stop(&self) -> Status {
        let ours = {
            let mut inner = lock(&self.inner);
            self.notice_exit(&mut inner);
            if inner.phase == Phase::Stopping {
                return Self::status_of(&inner);
            }
            inner.epoch += 1; // a start under way stops waiting
            if inner.phase == Phase::Starting {
                // Nothing is loaded yet: end the start at once.
                if let Some(mut tree) = take_tree(&mut inner) {
                    tree.terminate(self.timing.stop_wait);
                }
                inner.note = Some(STOPPED_NOTE.to_owned());
                inner.reason = None;
                return self.set(&mut inner, Phase::Off);
            }
            let ours = inner.tree.is_some();
            if ours {
                self.set(&mut inner, Phase::Stopping);
            }
            ours
        };
        let unloaded = self.unload_all();
        let mut inner = lock(&self.inner);
        inner.unloaded = unloaded;
        inner.reason = None;
        if ours {
            if let Some(mut tree) = take_tree(&mut inner) {
                tree.terminate(self.timing.stop_wait);
            }
            applog::event(
                applog::Level::Info,
                "local-ai",
                "stopped",
                &[("unloaded", unloaded.into())],
            );
            inner.note = Some(STOPPED_NOTE.to_owned());
            inner.version = None;
            return self.set(&mut inner, Phase::Off);
        }
        if inner.phase == Phase::On {
            // Started outside Observatory: never ended here.
            applog::event(
                applog::Level::Info,
                "local-ai",
                "models unloaded; outside ollama left running",
                &[("unloaded", unloaded.into())],
            );
            inner.note = Some(OUTSIDE_NOTE.to_owned());
            return self.announce(&mut inner);
        }
        Self::status_of(&inner)
    }

    /// At exit: Off for what Observatory started when `stop_on_close` (always on Linux),
    /// otherwise it is released to keep running. Never touches an Ollama it did not start. Returns what it did.
    pub fn shutdown(&self, stop_on_close: bool) -> &'static str {
        let tree = {
            let mut inner = lock(&self.inner);
            inner.epoch += 1;
            take_tree(&mut inner)
        };
        let Some(mut tree) = tree else {
            return "nothing started";
        };
        // S9: on Linux a tree can't outlive Observatory (`child.rs`), so it is always stopped
        // properly (models unloaded first) instead of being killed by a failed release.
        if !stop_on_close && OwnedTree::CAN_RELEASE {
            return match tree.release() {
                Ok(_) => "left running",
                Err(_) => "could not be left running",
            };
        }
        let _ = self.unload_all();
        tree.terminate(self.timing.stop_wait);
        "stopped"
    }

    /// Whether a process Observatory started is held now (running, starting or failing to
    /// answer). S9: on Linux the models folder depends on it.
    pub fn started_ours(&self) -> bool {
        lock(&self.inner).tree.is_some()
    }

    /// Waits (bounded) until no start or stop is under way. For the tests and the self-test.
    #[cfg(test)]
    pub fn settle(&self, within: Duration) -> Status {
        let until = Instant::now() + within;
        loop {
            let phase = lock(&self.inner).phase;
            if !matches!(phase, Phase::Starting | Phase::Stopping) || Instant::now() >= until {
                return Self::status_of(&lock(&self.inner));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The id of the process Observatory started, if one is running.
    #[cfg(test)]
    pub fn child_id(&self) -> Option<u32> {
        lock(&self.inner).tree.as_ref().map(OwnedTree::id)
    }
}
