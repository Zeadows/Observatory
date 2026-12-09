//! S8a: the "Local AI" On/Off control's state machine.
//!
//! States: `off`, `starting`, `on`, `stopping`, `failed` (with a reason; On again retries) and
//! `not-installed` (no verified `ollama.exe`). While `on`, the owner says who started Ollama:
//! `observatory` (this run started `ollama serve`) or `outside` (it was already answering,
//! usually Ollama's own tray app).
//!
//! **On** asks Ollama's `/api/version` first: if it answers, nothing is started. Otherwise the
//! verified `ollama.exe` (see `detect.rs`) is started as `ollama serve` in a job object of its
//! own (`observatory_core::child::spawn_tree`: no console window, killed with Observatory if it
//! crashes), with `OLLAMA_HOST=127.0.0.1:11434` so it only ever listens on this PC, its output
//! going to the app log under the D19 rules. A waiter then asks `/api/version` every
//! [`Timing::poll`] until it answers ([`Timing::health_timeout`]); if the process ends first or
//! the time runs out, the state is `failed` with the reason in plain words.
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
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How a start is made: the verified program, its arguments and the variables set for it.
#[derive(Clone, Debug)]
pub struct LaunchSpec {
    pub exe: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
}

impl LaunchSpec {
    /// `ollama serve`, listening on loopback only.
    pub fn ollama_serve(exe: PathBuf) -> Self {
        Self {
            exe,
            args: vec!["serve".into()],
            env: vec![("OLLAMA_HOST".into(), "127.0.0.1:11434".into())],
        }
    }
}

/// Where a start comes from.
pub enum Launch {
    /// Finds the program each time On is pressed (it may have been installed meanwhile).
    Find(Box<dyn Fn() -> Option<LaunchSpec> + Send + Sync>),
    /// Starting is turned off (the self-tests), with the reason shown.
    Disabled(&'static str),
}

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
}

const OUTSIDE_NOTE: &str = "Models were unloaded to free memory. Ollama was started outside Observatory, so it keeps running: to quit it, right-click the Ollama icon in the notification area (beside the clock) and choose Quit Ollama.";
const STOPPED_NOTE: &str =
    "Local AI is off: models were unloaded and the Ollama that Observatory started was stopped.";
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
pub const NOT_INSTALLED: &str =
    "Ollama isn't installed (or Observatory can't find it), so Local AI can't start.";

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

fn pipe_to_log(stream: impl Read + Send + 'static) {
    let verbose = applog::global().is_some_and(|l| l.verbose());
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { return };
            log_output_line(&line, verbose);
        }
    });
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
                reason: None,
                note: None,
                version: None,
                unloaded: 0,
                epoch: 0,
                announced: None,
            }),
            on_change,
        }
    }

    fn status_of(inner: &Inner) -> Status {
        Status {
            state: inner.phase.id(),
            owner: (inner.phase == Phase::On).then_some(if inner.tree.is_some() {
                "observatory"
            } else {
                "outside"
            }),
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
        inner.tree = None;
        if matches!(inner.phase, Phase::On | Phase::Starting) {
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
        let mut command = Command::new(&spec.exe);
        command
            .args(&spec.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &spec.env {
            command.env(k, v);
        }
        let mut tree = match spawn_tree(&mut command) {
            Ok(tree) => tree,
            Err(e) => {
                applog::event(
                    applog::Level::Warn,
                    "local-ai",
                    "start failed",
                    &[("error", applog::text(&e))],
                );
                inner.reason = Some(format!(
                    "Windows could not start Ollama: {e}. Try again, or start Ollama from the Start menu."
                ));
                return self.set(&mut inner, Phase::Failed);
            }
        };
        if let Some(out) = tree.child_mut().stdout.take() {
            pipe_to_log(out);
        }
        if let Some(err) = tree.child_mut().stderr.take() {
            pipe_to_log(err);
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
                let mut inner = lock(&self.inner);
                if inner.epoch != epoch || inner.phase != Phase::Starting {
                    return;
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
                if let Some(mut tree) = inner.tree.take() {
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
                if let Some(mut tree) = inner.tree.take() {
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
            if let Some(mut tree) = inner.tree.take() {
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

    /// At exit: Off for what Observatory started when `stop_on_close`, otherwise it is released
    /// to keep running. Never touches an Ollama it did not start. Returns what it did.
    pub fn shutdown(&self, stop_on_close: bool) -> &'static str {
        let tree = {
            let mut inner = lock(&self.inner);
            inner.epoch += 1;
            inner.tree.take()
        };
        let Some(mut tree) = tree else {
            return "nothing started";
        };
        if !stop_on_close {
            return match tree.release() {
                Ok(_) => "left running",
                Err(_) => "could not be left running",
            };
        }
        let _ = self.unload_all();
        tree.terminate(self.timing.stop_wait);
        "stopped"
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
