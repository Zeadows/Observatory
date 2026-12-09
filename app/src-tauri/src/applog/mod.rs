//! The local log file: `<app data dir>/logs/observatory.log` (D19: structured, private).
//!
//! **Format.** One line per event:
//!
//! ```text
//! <UTC ISO time> <LEVEL> <area> <event>: key=value key="value with spaces" …
//! 2026-12-09T14:32:05.123Z INFO chat turn: chat=abc model=qwen3:8b finish=Completed wall_ms=812 …
//! 2026-12-09T14:32:06.001Z ERROR command failed: command=dev_browse code=1a2b3c4d detail="… %USERPROFILE%\…"
//! ```
//!
//! `LEVEL` is `INFO`, `WARN` or `ERROR`; `area` is one word (`app`, `command`, `chat`, `side`,
//! `import`, `skills`, `ui`); `event` is a fixed phrase written in the code, never data; it ends
//! at the first `: `. Values with spaces are in double quotes (a `"` inside becomes `'`).
//! Grep with `^\S+ (INFO|WARN|ERROR) (\S+) ([^:]+):(.*)$`.
//!
//! **Privacy** ([`redact`]). Every value passes through [`Redactor`]: the owner's folders become
//! `%USERPROFILE%`, `%APPDATA%`, `%LOCALAPPDATA%` and `%TEMP%`; credentials and
//! `Authorization` values become `<redacted>`; in error texts path tails, other absolute paths
//! and `/skill` names are cut. Message text, prompts, system prompts, file contents and
//! settings other than model names are never passed to the log at all. Page errors keep only
//! their type and script location. A test checks each rule.
//!
//! **Verbose logging** is off by default. Setting the environment variable
//! `OBSERVATORY_LOG_VERBOSE=1` before starting the app keeps full (aliased) paths and skill names
//! in error texts and the page's error messages; it never adds prompts, content or credentials.
//!
//! **Size and retention.** When a line would take the file past [`MAX_BYTES`] (1 MiB) it
//! becomes `observatory.1.log`, `.1` becomes `.2` and the old `.2` is deleted: at most
//! [`KEEP`] + 1 files, about 3 MiB. At start-up older files beyond [`KEEP`], and rotated files
//! older than [`RETENTION_DAYS`] days, are deleted.
//!
//! **Diagnostics export** ([`Logger::export`], command `diag_export`) writes the app's version,
//! OS and aliased folders plus every log line, redacted again with the non-verbose rules, into
//! `<app data dir>/exports/observatory-diagnostics-<time>.txt`.
//!
//! Plain std, no extra crates. Logging never fails the caller: a log that cannot be written is
//! dropped.

pub mod redact;
#[cfg(test)]
mod tests;

pub use redact::Redactor;

use observatory_chats::now_iso;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// Rotate when the log file would grow past this.
pub const MAX_BYTES: u64 = 1024 * 1024;
/// How many older files are kept (`observatory.1.log`, `observatory.2.log`).
pub const KEEP: u32 = 2;
/// Older log files not written for this many days are deleted at start-up.
pub const RETENTION_DAYS: u64 = 14;
/// A longer line is cut to this many characters.
pub const MAX_LINE_CHARS: usize = 600;
/// One value is cut to this many characters.
pub const MAX_VALUE_CHARS: usize = 300;
/// Errors the page may log per minute; the rest are counted and dropped.
pub const UI_ERRORS_PER_MINUTE: u32 = 20;
/// The page's error text (verbose logging only) is cut to this many characters.
pub const UI_ERROR_CHARS: usize = 300;
/// The environment variable that turns verbose logging on (`1`).
pub const VERBOSE_ENV: &str = "OBSERVATORY_LOG_VERBOSE";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    fn label(self) -> &'static str {
        match self {
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        }
    }
}

/// What a value is, so the logger knows how to clean it.
pub enum Value {
    /// A number, an id, a model name, a state word: aliases and secrets still apply.
    Plain(String),
    /// A folder the code chose (the data dir): its alias form, or `<path>` outside the owner's
    /// known folders.
    Path(PathBuf),
    /// An error or panic text: the free-text rules (path tails, `/names`) apply.
    Text(String),
}

impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Plain(v.to_owned())
    }
}

impl From<String> for Value {
    fn from(v: String) -> Self {
        Value::Plain(v)
    }
}

macro_rules! plain_from {
    ($($t:ty),*) => {$(
        impl From<$t> for Value {
            fn from(v: $t) -> Self {
                Value::Plain(v.to_string())
            }
        }
    )*};
}
plain_from!(bool, u32, u64, usize, u128);

/// Shorthand for an error or panic text value.
pub fn text(v: impl std::fmt::Display) -> Value {
    Value::Text(v.to_string())
}

/// Shorthand for a path value.
pub fn path(p: &Path) -> Value {
    Value::Path(p.to_path_buf())
}

/// Counts the page's errors in the current minute.
struct UiBudget {
    window_start: Instant,
    used: u32,
    dropped: u32,
}

pub struct Logger {
    dir: PathBuf,
    max_bytes: u64,
    redactor: Redactor,
    verbose: bool,
    /// Serialises writes, rotation and exports.
    write: Mutex<()>,
    ui: Mutex<UiBudget>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One line of text: control characters (newlines included) become spaces, so a message can
/// never fake a second log line, and a long one is cut.
fn clean(text: &str, max_chars: usize) -> String {
    let mut out: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max_chars + 1)
        .collect();
    if out.chars().count() > max_chars {
        out = out.chars().take(max_chars).collect();
        out.push('…');
    }
    out
}

/// `value` or `"value with spaces"`; never empty, never a bare `=` or `"`.
fn quote(value: &str) -> String {
    let v = clean(value, MAX_VALUE_CHARS).replace('"', "'");
    if v.is_empty() || v.contains(char::is_whitespace) || v.contains('=') {
        format!("\"{v}\"")
    } else {
        v
    }
}

impl Logger {
    /// Logs into `<data_dir>/logs`, creating the folder. Verbose when
    /// `OBSERVATORY_LOG_VERBOSE=1`.
    pub fn open(data_dir: &Path) -> std::io::Result<Arc<Self>> {
        let verbose = std::env::var(VERBOSE_ENV).is_ok_and(|v| v.trim() == "1");
        Self::open_with(data_dir, MAX_BYTES, Redactor::from_env(), verbose)
    }

    pub fn open_with(
        data_dir: &Path,
        max_bytes: u64,
        redactor: Redactor,
        verbose: bool,
    ) -> std::io::Result<Arc<Self>> {
        let dir = data_dir.join("logs");
        fs::create_dir_all(&dir)?;
        let logger = Self {
            dir,
            max_bytes,
            redactor,
            verbose,
            write: Mutex::new(()),
            ui: Mutex::new(UiBudget {
                window_start: Instant::now(),
                used: 0,
                dropped: 0,
            }),
        };
        logger.prune(SystemTime::now());
        Ok(Arc::new(logger))
    }

    /// The folder holding the log files.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn verbose(&self) -> bool {
        self.verbose
    }

    pub fn redactor(&self) -> &Redactor {
        &self.redactor
    }

    /// `observatory.log`, or `observatory.<n>.log` for an older one (`n` from 1).
    pub fn file(&self, n: u32) -> PathBuf {
        if n == 0 {
            self.dir.join("observatory.log")
        } else {
            self.dir.join(format!("observatory.{n}.log"))
        }
    }

    /// A value as it is written: cleaned by its kind.
    fn render(&self, value: &Value) -> String {
        match value {
            Value::Plain(v) => redact::redact_secrets(&self.redactor.alias_paths(v)),
            Value::Path(p) => self.redactor.path(p, self.verbose),
            Value::Text(t) => self.redactor.text(t, self.verbose),
        }
    }

    /// Writes one structured line. `area` and `event` are fixed words from the code.
    pub fn event(&self, level: Level, area: &str, event: &str, fields: &[(&str, Value)]) {
        let mut line = format!("{} {} {area} {event}:", now_iso(), level.label());
        for (key, value) in fields {
            line.push(' ');
            line.push_str(key);
            line.push('=');
            line.push_str(&quote(&self.render(value)));
        }
        let line = format!("{}\n", clean(&line, MAX_LINE_CHARS));
        let _guard = lock(&self.write);
        let path = self.file(0);
        let size = fs::metadata(&path).map_or(0, |m| m.len());
        if size > 0 && size + line.len() as u64 > self.max_bytes {
            self.rotate();
        }
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = file.write_all(line.as_bytes());
        }
    }

    pub fn info(&self, area: &str, event: &str, fields: &[(&str, Value)]) {
        self.event(Level::Info, area, event, fields);
    }

    pub fn warn(&self, area: &str, event: &str, fields: &[(&str, Value)]) {
        self.event(Level::Warn, area, event, fields);
    }

    pub fn error(&self, area: &str, event: &str, fields: &[(&str, Value)]) {
        self.event(Level::Error, area, event, fields);
    }

    /// Shifts `observatory.log` to `.1`, `.1` to `.2`, and drops the old `.2`.
    fn rotate(&self) {
        let _ = fs::remove_file(self.file(KEEP));
        for n in (0..KEEP).rev() {
            let _ = fs::rename(self.file(n), self.file(n + 1));
        }
    }

    /// Retention: deletes `observatory.<n>.log` beyond [`KEEP`] (left by an older version) and
    /// rotated files last written more than [`RETENTION_DAYS`] days before `now`. The current
    /// `observatory.log` is never deleted. Returns how many files went.
    pub fn prune(&self, now: SystemTime) -> usize {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return 0;
        };
        let max_age = Duration::from_secs(RETENTION_DAYS * 24 * 60 * 60);
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(n) = name
                .strip_prefix("observatory.")
                .and_then(|r| r.strip_suffix(".log"))
                .and_then(|n| n.parse::<u32>().ok())
            else {
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() || n == 0 {
                continue;
            }
            let old = meta
                .modified()
                .ok()
                .and_then(|m| now.duration_since(m).ok())
                .is_some_and(|age| age > max_age);
            if (n > KEEP || old) && fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
        removed
    }

    /// An error the page caught (`window.onerror`, an unhandled rejection). Only its type and
    /// first script location are kept (its text can quote content), unless verbose logging is
    /// on. At most [`UI_ERRORS_PER_MINUTE`] a minute are written; when a minute ends after some
    /// were dropped, one line says how many. Returns whether this one was written.
    pub fn ui_error(&self, message: &str) -> bool {
        let (allowed, report_dropped) = {
            let mut ui = lock(&self.ui);
            let mut report_dropped = 0;
            if ui.window_start.elapsed() >= Duration::from_secs(60) {
                report_dropped = ui.dropped;
                *ui = UiBudget {
                    window_start: Instant::now(),
                    used: 0,
                    dropped: 0,
                };
            }
            let allowed = ui.used < UI_ERRORS_PER_MINUTE;
            if allowed {
                ui.used += 1;
            } else {
                ui.dropped += 1;
            }
            (allowed, report_dropped)
        };
        if report_dropped > 0 {
            self.warn(
                "ui",
                "errors not logged",
                &[
                    ("count", report_dropped.into()),
                    ("limit_per_minute", UI_ERRORS_PER_MINUTE.into()),
                ],
            );
        }
        if allowed {
            let (kind, at) = redact::ui_error_summary(message);
            let mut fields = vec![("type", Value::from(kind)), ("at", Value::from(at))];
            if self.verbose {
                fields.push(("detail", text(clean(message, UI_ERROR_CHARS))));
            }
            self.warn("ui", "page error", &fields);
        }
        allowed
    }

    /// Writes a diagnostics file into `exports_dir`: `header` (already safe values), then
    /// every log file, oldest first, each line redacted again with the non-verbose rules.
    /// Never overwrites a file. Returns the new file's path.
    pub fn export(&self, exports_dir: &Path, header: &[(&str, String)]) -> Result<PathBuf, String> {
        let mut out = String::from("Observatory diagnostics export\n");
        out.push_str(&format!("created={}\n", now_iso()));
        for (key, value) in header {
            out.push_str(&format!(
                "{key}={}\n",
                quote(&self.render(&Value::Plain(value.clone())))
            ));
        }
        out.push_str(if cfg!(windows) {
            "redaction=folders as %USERPROFILE% %APPDATA% %LOCALAPPDATA% %TEMP%; other paths <path>; credentials <redacted>; skill names /<skill>; no message text\n"
        } else {
            "redaction=the home folder as ~; other paths <path>; credentials <redacted>; skill names /<skill>; no message text\n"
        });
        {
            let _guard = lock(&self.write);
            for n in (0..=KEEP).rev() {
                let Ok(text) = fs::read_to_string(self.file(n)) else {
                    continue;
                };
                out.push_str(&format!(
                    "---- observatory{} ----\n",
                    if n == 0 {
                        String::new()
                    } else {
                        format!(".{n}")
                    }
                ));
                for line in text.lines() {
                    out.push_str(&clean(&self.redactor.text(line, false), MAX_LINE_CHARS * 2));
                    out.push('\n');
                }
            }
        }
        fs::create_dir_all(exports_dir)
            .map_err(|e| format!("Could not create the exports folder: {e}"))?;
        let base = export_file_name(&now_iso());
        let (stem, ext) = base.rsplit_once('.').unwrap_or((&base, "txt"));
        for k in 1..=20 {
            let name = if k == 1 {
                base.clone()
            } else {
                format!("{stem}-{k}.{ext}")
            };
            let target = exports_dir.join(&name);
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
            {
                Ok(mut f) => {
                    f.write_all(out.as_bytes())
                        .map_err(|e| format!("Could not write the diagnostics file: {e}"))?;
                    return Ok(target);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("Could not write the diagnostics file: {e}")),
            }
        }
        Err("Could not find a free name for the diagnostics file".to_owned())
    }
}

/// `observatory-diagnostics-2026-12-09-143205.txt` from an ISO time (made here, never from the
/// page).
pub fn export_file_name(iso_time: &str) -> String {
    let d: String = iso_time
        .chars()
        .take(19)
        .filter(char::is_ascii_digit)
        .collect();
    if d.len() == 14 {
        format!(
            "observatory-diagnostics-{}-{}-{}-{}.txt",
            &d[..4],
            &d[4..6],
            &d[6..8],
            &d[8..]
        )
    } else {
        "observatory-diagnostics.txt".to_owned()
    }
}

// ---- The app-wide logger ------------------------------------------------------------------

static GLOBAL: OnceLock<Arc<Logger>> = OnceLock::new();

/// Makes `logger` the app's logger (for [`info`], [`event`], [`logged`] and the panic hook).
/// Only the first call counts.
pub fn install(logger: &Arc<Logger>) {
    let _ = GLOBAL.set(Arc::clone(logger));
}

pub fn global() -> Option<&'static Arc<Logger>> {
    GLOBAL.get()
}

/// A structured line through the app's logger.
pub fn event(level: Level, area: &str, event: &str, fields: &[(&str, Value)]) {
    if let Some(l) = global() {
        l.event(level, area, event, fields);
    }
}

/// A free-text note (older call sites): `INFO app note: text="…"`, with the free-text rules.
pub fn info(message: &str) {
    event(Level::Info, "app", "note", &[("text", text(message))]);
}

/// The start-up line: version, run mode and the data folder (aliased; `-` when Windows did not
/// say where it is).
pub fn startup(logger: &Logger, data_dir: Option<&Path>, mode: &str) {
    logger.info(
        "app",
        "startup",
        &[
            ("version", env!("CARGO_PKG_VERSION").into()),
            ("mode", mode.into()),
            ("data_dir", data_dir.map_or_else(|| "-".into(), path)),
            ("verbose", logger.verbose().into()),
        ],
    );
}

/// Logs a command's error before it goes back to the page, and passes it on unchanged. The log
/// keeps the command, a stable code and the redacted text.
pub fn logged<T>(command: &str, result: Result<T, String>) -> Result<T, String> {
    if let (Err(error), Some(l)) = (&result, global()) {
        log_command_error(l, command, error);
    }
    result
}

pub fn log_command_error(log: &Logger, command: &str, error: &str) {
    let detail = log.redactor().text(error, log.verbose());
    log.error(
        "command",
        "failed",
        &[
            ("command", command.into()),
            (
                "code",
                redact::error_code(command, &log.redactor().text(error, false)).into(),
            ),
            ("detail", Value::Plain(detail)),
        ],
    );
}

/// Writes panics to the log (then lets the previous hook run, which prints to stderr). The
/// line is written before the process unwinds or aborts.
pub fn install_panic_hook(logger: &Arc<Logger>) {
    let logger = Arc::clone(logger);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log_panic(&logger, "panic", info);
        previous(info);
    }));
}

/// Logs a panic as `ERROR app <event>: thread=… at=<file> line=… kind=… chars=…`. A panic's message
/// can quote data (a string-slice panic quotes the text it cut), so only its kind and length are
/// kept; with verbose logging the message is added, redacted like any error text.
pub fn log_panic(logger: &Logger, event: &str, info: &std::panic::PanicHookInfo<'_>) {
    let location = info.location().map(|l| (l.file(), l.line()));
    let thread = std::thread::current();
    let fields = panic_fields(
        thread.name().unwrap_or("unnamed"),
        location,
        info.payload(),
        logger.verbose(),
    );
    logger.error("app", event, &fields);
}

/// The standard library's panic messages, by how they start: the kind is the label, never the
/// message's own text.
const PANIC_KINDS: [(&str, &str); 16] = [
    ("byte index", "string_slice"),
    ("start byte index", "string_slice"),
    ("end byte index", "string_slice"),
    ("index out of bounds", "index_out_of_bounds"),
    ("range start index", "slice_range"),
    ("range end index", "slice_range"),
    ("slice index", "slice_range"),
    ("called `Option::unwrap()`", "unwrap_none"),
    ("called `Option::expect()`", "unwrap_none"),
    ("called `Result::unwrap()`", "unwrap_err"),
    ("attempt to ", "arithmetic"),
    ("assertion", "assertion"),
    ("already borrowed", "borrow"),
    ("already mutably borrowed", "borrow"),
    ("explicit panic", "explicit"),
    ("not implemented", "explicit"),
];

/// The fields [`log_panic`] writes, from the panic's parts (separate so tests can call it).
pub fn panic_fields(
    thread: &str,
    location: Option<(&str, u32)>,
    payload: &(dyn std::any::Any + Send),
    verbose: bool,
) -> Vec<(&'static str, Value)> {
    let message = payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned());
    let kind = match &message {
        None => "other_payload",
        Some(m) => PANIC_KINDS
            .iter()
            .find(|(start, _)| m.starts_with(start))
            .map_or("message", |(_, kind)| kind),
    };
    let mut fields = vec![
        ("thread", Value::from(thread)),
        // Our own files are relative (`app\src-tauri\src\…`); a dependency's is a full path under
        // the profile, so it is logged as a path (aliased).
        (
            "at",
            match location {
                None => Value::from("-"),
                Some((f, _)) if Path::new(f).is_absolute() => path(Path::new(f)),
                Some((f, _)) => Value::from(f),
            },
        ),
        ("line", Value::from(location.map_or(0, |(_, l)| l))),
        ("kind", Value::from(kind)),
        (
            "chars",
            Value::from(message.as_ref().map_or(0, |m| m.chars().count())),
        ),
    ];
    if verbose && let Some(m) = message {
        fields.push(("message", text(m)));
    }
    fields
}
