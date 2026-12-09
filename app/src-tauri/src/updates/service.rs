//! S8b: the update state machine behind the `updates_*` commands, independent of Tauri (the
//! plugin is behind [`Source`], `plugin.rs`) so it can be tested.
//!
//! States: `idle` (nothing checked yet in this run), `checking`, `none` (up to date),
//! `available` (a newer version, with its notes; nothing downloaded), `downloading`, `ready`
//! (downloaded and its signature checked; asks to restart), `installing`, `failed` (with the
//! reason in plain words). Every change is told to the change hook (the app emits it as the
//! `updates` event).

use crate::applog;
use observatory_chats::{SettingsStore, now_iso};
use serde::Serialize;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// A newer version, as the update information describes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Release {
    pub version: String,
    /// The release notes (plain text; the page shows them as text, never as HTML).
    pub notes: String,
    /// When it was published (RFC 3339), if the information says.
    pub date: Option<String>,
}

/// Where updates come from: the updater plugin in the app, a stand-in in the tests.
pub trait Source: Send + Sync {
    /// Asks for the update information. `Some` when a newer version exists.
    fn check(&self) -> Result<Option<Release>, String>;
    /// Downloads the release found by the last check and checks its signature. `progress`
    /// gets `(received, total)`; `cancel` stops it.
    fn download(
        &self,
        progress: &mut dyn FnMut(u64, Option<u64>),
        cancel: &AtomicBool,
    ) -> Result<(), String>;
    /// Runs the downloaded installer in update mode. In the app this ends Observatory (after an
    /// orderly shutdown) and does not return when it works.
    fn install(&self) -> Result<(), String>;
}

/// The self-tests' source: never contacts anything.
pub struct NoSource;

pub const NO_SOURCE: &str = "The self-test never checks for updates.";

impl Source for NoSource {
    fn check(&self) -> Result<Option<Release>, String> {
        Err(NO_SOURCE.to_owned())
    }

    fn download(
        &self,
        _progress: &mut dyn FnMut(u64, Option<u64>),
        _cancel: &AtomicBool,
    ) -> Result<(), String> {
        Err(NO_SOURCE.to_owned())
    }

    fn install(&self) -> Result<(), String> {
        Err(NO_SOURCE.to_owned())
    }
}

/// What the page shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub state: &'static str,
    /// The saved mode (`ask`, `download`, `off`).
    pub mode: String,
    /// Whether the owner has been told what a check sends.
    pub disclosed: bool,
    /// This version.
    pub current: String,
    pub release: Option<Release>,
    pub received: u64,
    pub total: Option<u64>,
    pub reason: Option<String>,
    /// When the last check finished (ISO time), in this run.
    pub checked_at: Option<String>,
    /// What a check contacts, for the disclosure.
    pub host: &'static str,
    /// S9: whether this system downloads and installs updates (false on Linux: the page opens
    /// [`super::RELEASES_PAGE`] instead).
    pub can_install: bool,
    /// S9: the releases page, for systems that don't install updates themselves.
    pub releases_page: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Checking,
    None,
    Available,
    Downloading,
    Ready,
    Installing,
    Failed,
}

impl Phase {
    fn id(self) -> &'static str {
        match self {
            Phase::Idle => "idle",
            Phase::Checking => "checking",
            Phase::None => "none",
            Phase::Available => "available",
            Phase::Downloading => "downloading",
            Phase::Ready => "ready",
            Phase::Installing => "installing",
            Phase::Failed => "failed",
        }
    }

    fn busy(self) -> bool {
        matches!(
            self,
            Phase::Checking | Phase::Downloading | Phase::Installing
        )
    }
}

struct Inner {
    phase: Phase,
    release: Option<Release>,
    received: u64,
    total: Option<u64>,
    reason: Option<String>,
    checked_at: Option<String>,
    cancel: Option<Arc<AtomicBool>>,
}

pub type OnChange = Box<dyn Fn(&Status) + Send + Sync>;

pub struct UpdateService {
    source: Arc<dyn Source>,
    settings: Arc<SettingsStore>,
    current: String,
    inner: Mutex<Inner>,
    on_change: OnChange,
}

pub const BUSY: &str = "An update check or download is already under way.";

/// S9: why there is no download on Linux.
pub const NO_DOWNLOAD_HERE: &str = "On Linux, Observatory doesn't download or install updates. Open the releases page to get the new version.";

fn lock(m: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl UpdateService {
    pub fn new(
        source: Arc<dyn Source>,
        settings: Arc<SettingsStore>,
        current: impl Into<String>,
        on_change: OnChange,
    ) -> Self {
        Self {
            source,
            settings,
            current: current.into(),
            inner: Mutex::new(Inner {
                phase: Phase::Idle,
                release: None,
                received: 0,
                total: None,
                reason: None,
                checked_at: None,
                cancel: None,
            }),
            on_change,
        }
    }

    /// `(mode, disclosed)` from the settings (the defaults when unreadable).
    fn choices(&self) -> (String, bool) {
        match self.settings.get() {
            Ok(s) => {
                let u = s.updates();
                (
                    s.update_mode(),
                    u.get("disclosed")
                        .and_then(observatory_chats::JsonValue::as_bool)
                        == Some(true),
                )
            }
            Err(_) => ("ask".to_owned(), false),
        }
    }

    fn status_of(&self, inner: &Inner) -> Status {
        let (mode, disclosed) = self.choices();
        Status {
            state: inner.phase.id(),
            mode,
            disclosed,
            current: self.current.clone(),
            release: inner.release.clone(),
            received: inner.received,
            total: inner.total,
            reason: inner.reason.clone(),
            checked_at: inner.checked_at.clone(),
            host: super::HOST,
            can_install: super::CAN_INSTALL,
            releases_page: super::RELEASES_PAGE,
        }
    }

    fn set(&self, inner: &mut Inner, phase: Phase) -> Status {
        inner.phase = phase;
        let status = self.status_of(inner);
        (self.on_change)(&status);
        status
    }

    pub fn status(&self) -> Status {
        self.status_of(&lock(&self.inner))
    }

    /// At start-up (on a thread of its own): nothing at all when the mode is `off` or the owner
    /// has not been told yet; otherwise one check, and in `download` mode the download too
    /// (S9: not on Linux, which never downloads).
    /// Returns what it did, for the log.
    pub fn on_startup(&self) -> &'static str {
        let (mode, disclosed) = self.choices();
        if mode == "off" {
            return "off: not checked";
        }
        if !disclosed {
            return "not checked: the owner hasn't been told yet";
        }
        match self.check() {
            // S9: never downloaded where updates aren't installed (Linux).
            Ok(s) if s.state == "available" && mode == "download" && super::CAN_INSTALL => {
                match self.download(|_| {}) {
                    Ok(_) => "checked and downloaded",
                    Err(_) => "checked; download failed",
                }
            }
            Ok(_) => "checked",
            Err(_) => "check failed",
        }
    }

    /// One check (the start-up check, or "Check for updates now").
    pub fn check(&self) -> Result<Status, String> {
        {
            let mut inner = lock(&self.inner);
            if inner.phase.busy() {
                return Err(BUSY.to_owned());
            }
            if inner.phase == Phase::Ready {
                // Already downloaded: nothing new to ask for in this run.
                return Ok(self.status_of(&inner));
            }
            inner.reason = None;
            self.set(&mut inner, Phase::Checking);
        }
        applog::event(
            applog::Level::Info,
            "updates",
            "check started",
            &[("host", super::HOST.into())],
        );
        let found = self.source.check();
        let mut inner = lock(&self.inner);
        inner.checked_at = Some(now_iso());
        match found {
            Ok(Some(release)) => {
                applog::event(
                    applog::Level::Info,
                    "updates",
                    "update available",
                    &[("version", applog::text(&release.version))],
                );
                inner.release = Some(release);
                Ok(self.set(&mut inner, Phase::Available))
            }
            Ok(None) => {
                applog::event(applog::Level::Info, "updates", "up to date", &[]);
                inner.release = None;
                Ok(self.set(&mut inner, Phase::None))
            }
            Err(reason) => {
                applog::event(
                    applog::Level::Warn,
                    "updates",
                    "check failed",
                    &[("error", applog::text(&reason))],
                );
                inner.reason = Some(reason.clone());
                self.set(&mut inner, Phase::Failed);
                Err(reason)
            }
        }
    }

    /// Downloads the release found by the last check (after the owner said yes, or at start-up
    /// in `download` mode). `progress` gets `{received, total}`.
    pub fn download(&self, mut progress: impl FnMut(Value)) -> Result<Status, String> {
        if !super::CAN_INSTALL {
            return Err(NO_DOWNLOAD_HERE.to_owned());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut inner = lock(&self.inner);
            if inner.phase.busy() {
                return Err(BUSY.to_owned());
            }
            if inner.phase == Phase::Ready {
                return Ok(self.status_of(&inner));
            }
            if inner.release.is_none() {
                return Err("There is no update to download. Check for updates first.".to_owned());
            }
            inner.received = 0;
            inner.total = None;
            inner.reason = None;
            inner.cancel = Some(Arc::clone(&cancel));
            self.set(&mut inner, Phase::Downloading);
        }
        let mut last = std::time::Instant::now();
        let result = self.source.download(
            &mut |received, total| {
                {
                    let mut inner = lock(&self.inner);
                    inner.received = received;
                    inner.total = total;
                }
                if last.elapsed() >= std::time::Duration::from_millis(200)
                    || total == Some(received)
                {
                    last = std::time::Instant::now();
                    progress(serde_json::json!({"received": received, "total": total}));
                }
            },
            &cancel,
        );
        let mut inner = lock(&self.inner);
        inner.cancel = None;
        if cancel.load(Ordering::Acquire) {
            inner.received = 0;
            inner.total = None;
            applog::event(applog::Level::Info, "updates", "download cancelled", &[]);
            return Ok(self.set(&mut inner, Phase::Available));
        }
        match result {
            Ok(()) => {
                applog::event(
                    applog::Level::Info,
                    "updates",
                    "downloaded and signature checked",
                    &[],
                );
                Ok(self.set(&mut inner, Phase::Ready))
            }
            Err(reason) => {
                applog::event(
                    applog::Level::Warn,
                    "updates",
                    "download failed",
                    &[("error", applog::text(&reason))],
                );
                inner.reason = Some(reason.clone());
                self.set(&mut inner, Phase::Failed);
                Err(reason)
            }
        }
    }

    /// Stops a download. Returns whether one was running.
    pub fn cancel(&self) -> bool {
        match lock(&self.inner).cancel.as_ref() {
            Some(flag) => {
                flag.store(true, Ordering::Release);
                true
            }
            None => false,
        }
    }

    /// Installs the downloaded update (after the owner pressed "Restart and update"). In the app
    /// Observatory closes in an orderly way and the installer restarts it.
    pub fn install(&self) -> Result<Status, String> {
        {
            let mut inner = lock(&self.inner);
            if inner.phase != Phase::Ready {
                return Err(
                    "The update isn't downloaded yet. Download it first, then restart.".to_owned(),
                );
            }
            self.set(&mut inner, Phase::Installing);
        }
        applog::event(applog::Level::Info, "updates", "installing", &[]);
        match self.source.install() {
            Ok(()) => Ok(self.status()),
            Err(reason) => {
                let mut inner = lock(&self.inner);
                inner.reason = Some(reason.clone());
                self.set(&mut inner, Phase::Failed);
                Err(reason)
            }
        }
    }
}
