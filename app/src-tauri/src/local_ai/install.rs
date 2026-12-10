//! S8b: the one-click Ollama install (owner's decision 2026-12-09), only after the owner presses
//! the labelled button.
//!
//! 1. **Download** Ollama's Windows installer from [`OLLAMA_SETUP_URL`] with Windows' own
//!    `curl.exe` (in the folder `GetSystemDirectoryW` names, by absolute path; no new library):
//!    HTTPS only, also for redirects (`--proto =https --proto-redir =https`), no `.curlrc`
//!    (`-q`), and an empty environment but `SystemRoot` (so no CA bundle, proxy or config from
//!    variables: [`plain_env`]), into `<data>\downloads\OllamaSetup.exe.part`. At most
//!    [`MAX_BYTES`]: curl's `--max-filesize` when the size is announced, and Observatory watches
//!    the growing file and stops curl past the limit when it isn't. Progress is the part file's
//!    size against the `Content-Length` curl writes to its header file. Cancel ends curl; a
//!    cancelled or failed download leaves nothing behind.
//! 2. **Verify** it: the finished file is opened so nobody can change it
//!    (`signature::open_locked`), and must carry a valid Authenticode signature from Ollama Inc.
//!    (`trust.rs`). A file that fails is deleted and never run.
//! 3. **Run** Ollama's normal, visible installer for the current user, with no switches and no
//!    elevation (Windows refuses a program that asks for administrator rights, and the reason is
//!    shown), while still holding the checked handle so the file can't be swapped before it
//!    starts. Observatory waits for it to close, deletes the file and looks for Ollama again.
//!
//! The download address is fixed in release builds; only the tests point it at a local server.

use super::trust;
use crate::applog;
use observatory_core::signature::{self, Publisher};
use serde_json::{Value, json};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Where Ollama's Windows installer comes from.
pub const OLLAMA_SETUP_URL: &str = "https://ollama.com/download/OllamaSetup.exe";
/// The largest installer accepted (Ollama's is about 1 to 2 GB).
pub const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Room kept free on the drive beyond the installer's size.
pub const DISK_MARGIN_BYTES: u64 = 256 * 1024 * 1024;
/// The installer's file name in the downloads folder.
pub const FILE_NAME: &str = "OllamaSetup.exe";
const PROGRESS_EVERY: Duration = Duration::from_millis(200);
const POLL: Duration = Duration::from_millis(50);

/// Runs a checked installer and waits for it to close. `held` is the checked file's locked
/// handle: keep it until the program has started. Returns its exit code.
pub trait Runner: Send + Sync {
    fn run(&self, exe: &Path, held: File) -> Result<Option<i32>, String>;
}

/// The app's runner: the installer's own window, no switches, no elevation, not in a job (if
/// Observatory closes, the installer carries on).
pub struct VisibleRunner;

/// Windows' "The requested operation requires elevation".
const ERROR_ELEVATION_REQUIRED: i32 = 740;

impl Runner for VisibleRunner {
    fn run(&self, exe: &Path, held: File) -> Result<Option<i32>, String> {
        let spawned = Command::new(exe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        drop(held);
        let mut child = spawned.map_err(|e| {
            if e.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED) {
                "Ollama's installer asked for administrator rights, which Observatory never gives. Download Ollama yourself from ollama.com and run its installer.".to_owned()
            } else {
                format!("Windows could not start Ollama's installer: {e}.")
            }
        })?;
        applog::event(
            applog::Level::Info,
            "local-ai",
            "ollama installer started",
            &[("pid", child.id().into())],
        );
        child
            .wait()
            .map(|s| s.code())
            .map_err(|e| format!("Observatory lost track of Ollama's installer: {e}."))
    }
}

/// The one-click install.
pub struct Installer {
    url: String,
    curl: PathBuf,
    dir: PathBuf,
    publisher: Publisher,
    runner: Arc<dyn Runner>,
    /// The largest download accepted ([`MAX_BYTES`]; smaller in tests).
    max_bytes: u64,
    /// Tests only: allow plain HTTP to the local stand-in server, and no proxy.
    #[cfg(test)]
    local_http: bool,
    running: Mutex<Option<Arc<AtomicBool>>>,
}

/// `<System32>\curl.exe`, with the folder from Windows itself (`GetSystemDirectoryW`, not the
/// `SystemRoot` variable), or `None` when Windows doesn't say where it is.
pub fn system_curl() -> Option<PathBuf> {
    observatory_core::sysdirs::system_directory().map(|dir| dir.join("curl.exe"))
}

/// Gives `c` an empty environment but `SystemRoot` (Windows' networking needs it), so nothing
/// curl reads from variables applies: `CURL_CA_BUNDLE`, `SSL_CERT_FILE`, `SSL_CERT_DIR`,
/// `HTTPS_PROXY`/`https_proxy`, `ALL_PROXY`, `NO_PROXY`, `CURL_HOME`, `HOME`, `APPDATA` (where a
/// `.curlrc` would be), `SSLKEYLOGFILE`, `CURL_SSL_BACKEND`, and any others. A proxy set only
/// through variables is therefore not used: the manual download still works then.
pub fn plain_env(c: &mut Command) {
    c.env_clear();
    if let Some(windows) = observatory_core::sysdirs::windows_directory() {
        c.env("SystemRoot", windows);
    }
}

/// How the install ended (the page shows it; `check` is the fresh system check).
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Cancelled,
    /// The installer ran and closed with this exit code.
    Ran(Option<i32>),
}

/// The newest `Content-Length` in curl's header file (each redirect adds a block; the last
/// one is the file's).
pub fn content_length(headers: &str) -> Option<u64> {
    let mut length = None;
    for line in headers.lines() {
        let lower = line.trim().to_ascii_lowercase();
        if lower.starts_with("http/") {
            length = None;
        } else if let Some(v) = lower.strip_prefix("content-length:") {
            length = v.trim().parse().ok();
        }
    }
    length
}

/// The last HTTP status in curl's header file.
pub fn last_status(headers: &str) -> Option<u16> {
    headers
        .lines()
        .rfind(|l| l.to_ascii_lowercase().starts_with("http/"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
}

/// curl's exit code in plain words.
pub fn curl_failure(code: Option<i32>, status: Option<u16>) -> String {
    let what = match (code, status) {
        (Some(22), Some(s)) => format!("ollama.com answered with an error ({s})"),
        (Some(22), None) => "ollama.com answered with an error".to_owned(),
        (Some(6), _) => "ollama.com could not be found (is this PC online?)".to_owned(),
        (Some(7), _) => "Observatory could not connect to ollama.com".to_owned(),
        (Some(28), _) => "the connection stalled or timed out".to_owned(),
        (Some(35 | 60), _) => "the secure connection to ollama.com failed".to_owned(),
        (Some(63), _) => "the file was larger than any Ollama installer should be".to_owned(),
        (Some(23), _) => "the file could not be written (is the drive full?)".to_owned(),
        (Some(1), _) => "the download address was refused (only HTTPS is allowed)".to_owned(),
        (Some(c), _) => format!("curl stopped with error {c}"),
        (None, _) => "curl was stopped".to_owned(),
    };
    format!(
        "Ollama's installer could not be downloaded: {what}. Nothing was installed and the partial file was deleted. Try again, or download Ollama yourself from ollama.com."
    )
}

/// Start-up: deletes what an install interrupted by a crash or power cut left in `dir` (the
/// installer, its part file and curl's header file; nothing else). No install runs yet then.
/// Returns how many files were removed.
pub fn sweep_leftovers(dir: &Path) -> usize {
    [
        FILE_NAME.to_owned(),
        format!("{FILE_NAME}.part"),
        format!("{FILE_NAME}.headers"),
    ]
    .iter()
    .map(|name| dir.join(name))
    .filter(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file()))
    .filter(|p| std::fs::remove_file(p).is_ok())
    .count()
}

/// The download grew past [`MAX_BYTES`].
fn too_large() -> String {
    "The download from ollama.com was larger than any Ollama installer should be, so it was stopped and deleted. Nothing was installed. Try again later, or download Ollama yourself from ollama.com.".to_owned()
}

fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
}

impl Installer {
    /// The app's install: [`OLLAMA_SETUP_URL`], Windows' curl, into `dir`, pinned to Ollama.
    pub fn new(dir: PathBuf) -> Self {
        Self {
            url: OLLAMA_SETUP_URL.to_owned(),
            curl: system_curl().unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\curl.exe")),
            dir,
            publisher: signature::OLLAMA,
            runner: Arc::new(VisibleRunner),
            max_bytes: MAX_BYTES,
            #[cfg(test)]
            local_http: false,
            running: Mutex::new(None),
        }
    }

    /// Tests only: a local `http://127.0.0.1` stand-in for ollama.com, another pinned publisher
    /// and a runner that never runs anything. (S9: the install tests are Windows-only.)
    #[cfg(test)]
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn for_test(
        dir: PathBuf,
        url: String,
        publisher: Publisher,
        runner: Arc<dyn Runner>,
    ) -> Self {
        Self {
            url,
            publisher,
            runner,
            local_http: true,
            ..Self::new(dir)
        }
    }

    /// Tests only: a smaller size limit.
    #[cfg(test)]
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn with_max_bytes(mut self, max: u64) -> Self {
        self.max_bytes = max;
        self
    }

    pub fn part_path(&self) -> PathBuf {
        self.dir.join(format!("{FILE_NAME}.part"))
    }

    pub fn file_path(&self) -> PathBuf {
        self.dir.join(FILE_NAME)
    }

    fn headers_path(&self) -> PathBuf {
        self.dir.join(format!("{FILE_NAME}.headers"))
    }

    fn clean_up(&self) {
        remove(&self.part_path());
        remove(&self.headers_path());
        remove(&self.file_path());
    }

    pub(crate) fn curl_command(&self) -> Command {
        let mut c = Command::new(&self.curl);
        plain_env(&mut c);
        // `-q` must come first: no .curlrc.
        c.arg("-q");
        #[cfg(test)]
        let protocols = if self.local_http { "=http" } else { "=https" };
        #[cfg(not(test))]
        let protocols = "=https";
        c.args(["--proto", protocols, "--proto-redir", protocols]);
        #[cfg(test)]
        if self.local_http {
            c.args(["--noproxy", "*"]);
        }
        c.args([
            "--fail",
            "--location",
            "--max-redirs",
            "5",
            "--silent",
            "--show-error",
            "--connect-timeout",
            "30",
            // Give up when fewer than 1 KB/s arrive for a whole minute.
            "--speed-limit",
            "1024",
            "--speed-time",
            "60",
            "--max-filesize",
        ])
        .arg(self.max_bytes.to_string())
        .arg("--dump-header")
        .arg(self.headers_path())
        .arg("--output")
        .arg(self.part_path())
        .arg(&self.url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
        c
    }

    /// Whether an install is under way.
    pub fn busy(&self) -> bool {
        self.running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// Cancels the download, if one is running (a running installer is the owner's own window
    /// and is not touched). Returns whether a download was running.
    pub fn cancel(&self) -> bool {
        match self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            Some(flag) => {
                flag.store(true, Ordering::Release);
                true
            }
            None => false,
        }
    }

    /// Downloads, checks and runs the installer. `progress` gets `{phase, received, total}`
    /// (`phase`: `downloading`, `checking`, `installing`). An error is the reason in plain words.
    pub fn install(&self, mut progress: impl FnMut(Value)) -> Result<Outcome, String> {
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut slot = self.running.lock().unwrap_or_else(PoisonError::into_inner);
            if slot.is_some() {
                return Err("Ollama is already being installed. Wait for it to finish.".to_owned());
            }
            *slot = Some(Arc::clone(&cancel));
        }
        let result = self.install_inner(&cancel, &mut progress);
        *self.running.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.clean_up();
        let word = match &result {
            Ok(Outcome::Cancelled) => "cancelled".to_owned(),
            Ok(Outcome::Ran(code)) => format!(
                "installer closed ({})",
                code.map_or_else(|| "-".to_owned(), |c| c.to_string())
            ),
            Err(_) => "failed".to_owned(),
        };
        applog::event(
            applog::Level::Info,
            "local-ai",
            "ollama install ended",
            &[("outcome", word.into())],
        );
        result
    }

    fn install_inner(
        &self,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Value),
    ) -> Result<Outcome, String> {
        if !self.curl.is_file() {
            return Err("Windows' own download tool (curl.exe in System32) is missing, so Observatory can't download Ollama. Download it yourself from ollama.com.".to_owned());
        }
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("Observatory could not make its downloads folder: {e}."))?;
        self.clean_up();
        applog::event(
            applog::Level::Info,
            "local-ai",
            "ollama download started",
            &[],
        );
        let mut child = observatory_core::child::spawn_supervised(&mut self.curl_command())
            .map_err(|e| format!("Windows could not start curl.exe: {e}."))?;
        let mut stderr = child.stderr.take();
        let errors = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(s) = stderr.as_mut() {
                let _ = s.take(4096).read_to_string(&mut text);
            }
            text
        });
        let free = super::detect::free_bytes(&self.dir);
        let mut last_sent: Option<Instant> = None;
        let mut too_big: Option<String> = None;
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break Some(status);
            }
            let headers = std::fs::read_to_string(self.headers_path()).unwrap_or_default();
            let total = content_length(&headers);
            if too_big.is_none()
                && let (Some(total), Some(free)) = (total, free)
                && free < total.saturating_add(DISK_MARGIN_BYTES)
            {
                too_big = Some(format!(
                    "There isn't enough free space for Ollama's installer: it needs about {} and the drive holding Observatory's data has {} free. Free some space and try again.",
                    super::service::gb(total.saturating_add(DISK_MARGIN_BYTES)),
                    super::service::gb(free)
                ));
                cancel.store(true, Ordering::Release);
            }
            // Without a Content-Length curl can't apply --max-filesize up front: watch the file.
            let received = std::fs::metadata(self.part_path()).map_or(0, |m| m.len());
            if too_big.is_none() && received > self.max_bytes {
                too_big = Some(too_large());
                cancel.store(true, Ordering::Release);
            }
            if cancel.load(Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            if last_sent.is_none_or(|t| t.elapsed() >= PROGRESS_EVERY) {
                progress(json!({"phase": "downloading", "received": received, "total": total}));
                last_sent = Some(Instant::now());
            }
            std::thread::sleep(POLL);
        };
        let curl_said = errors.join().unwrap_or_default();
        let Some(status) = status else {
            remove(&self.part_path());
            return match too_big {
                Some(reason) => Err(reason),
                None => Ok(Outcome::Cancelled),
            };
        };
        if !status.success() {
            let headers = std::fs::read_to_string(self.headers_path()).unwrap_or_default();
            applog::event(
                applog::Level::Warn,
                "local-ai",
                "ollama download failed",
                &[
                    ("code", applog::text(status.code().unwrap_or(-1))),
                    ("curl", applog::text(curl_said.trim())),
                ],
            );
            remove(&self.part_path());
            if status.code() == Some(63) {
                return Err(too_large());
            }
            return Err(curl_failure(status.code(), last_status(&headers)));
        }
        let received = std::fs::metadata(self.part_path()).map_or(0, |m| m.len());
        if received > self.max_bytes {
            remove(&self.part_path());
            return Err(too_large());
        }
        progress(json!({"phase": "checking", "received": received, "total": received}));
        std::fs::rename(self.part_path(), self.file_path())
            .map_err(|e| format!("Observatory could not finish the download: {e}."))?;
        self.run_checked(progress)
    }

    /// Checks the downloaded installer and, only if it is Ollama's, runs it. Refuses (and
    /// deletes) anything else.
    pub fn run_checked(&self, progress: &mut dyn FnMut(Value)) -> Result<Outcome, String> {
        let path = self.file_path();
        let held = signature::open_locked(&path)
            .map_err(|e| format!("Observatory could not open the downloaded installer: {e}."))?;
        if let Err(e) = signature::check_publisher(&path, &held, self.publisher) {
            trust::log_refusal("ollama installer refused", &path, &e);
            drop(held);
            remove(&path);
            return Err(trust::installer_refusal(&e));
        }
        applog::event(
            applog::Level::Info,
            "local-ai",
            "ollama installer verified",
            &[],
        );
        progress(json!({"phase": "installing"}));
        let code = self.runner.run(&path, held)?;
        Ok(Outcome::Ran(code))
    }
}
