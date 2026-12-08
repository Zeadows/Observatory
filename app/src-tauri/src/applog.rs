//! The local log file: `<app data dir>/logs/observatory.log`.
//!
//! One line per event: `<UTC ISO timestamp> <LEVEL> <message>`. The file is capped: when a
//! line would take it past [`MAX_BYTES`] (1 MiB) it becomes `observatory.1.log`, the old `.1`
//! becomes `.2` and the old `.2` is deleted, so the log never grows beyond about 3 MiB.
//! Plain std, no extra crates. Logging never fails the caller: a log that cannot be written
//! is dropped.
//!
//! What is logged: start and shutdown, errors returned to the page (command name and text),
//! chat turns (ids, model, how they ended, timings, token counts), GPU monitor state changes,
//! panics and the page's own errors. What is never logged: message text, prompts, system
//! prompts, file contents or settings other than model names. Callers pass only what is safe.

use observatory_chats::now_iso;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Rotate when the log file would grow past this.
pub const MAX_BYTES: u64 = 1024 * 1024;
/// How many older files are kept (`observatory.1.log`, `observatory.2.log`).
pub const KEEP: u32 = 2;
/// A longer message is cut to this many characters.
pub const MAX_LINE_CHARS: usize = 600;
/// Errors the page may log per minute; the rest are counted and dropped.
pub const UI_ERRORS_PER_MINUTE: u32 = 20;
/// The page's error text is cut to this many characters.
pub const UI_ERROR_CHARS: usize = 300;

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

/// Counts the page's errors in the current minute.
struct UiBudget {
    window_start: Instant,
    used: u32,
    dropped: u32,
}

pub struct Logger {
    dir: PathBuf,
    max_bytes: u64,
    /// Serialises writes and rotation.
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

impl Logger {
    /// Logs into `<data_dir>/logs`, creating the folder.
    pub fn open(data_dir: &Path) -> std::io::Result<Arc<Self>> {
        Self::open_with_cap(data_dir, MAX_BYTES)
    }

    pub fn open_with_cap(data_dir: &Path, max_bytes: u64) -> std::io::Result<Arc<Self>> {
        let dir = data_dir.join("logs");
        fs::create_dir_all(&dir)?;
        Ok(Arc::new(Self {
            dir,
            max_bytes,
            write: Mutex::new(()),
            ui: Mutex::new(UiBudget {
                window_start: Instant::now(),
                used: 0,
                dropped: 0,
            }),
        }))
    }

    /// The folder holding the log files.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// `observatory.log`, or `observatory.<n>.log` for an older one (`n` from 1).
    pub fn file(&self, n: u32) -> PathBuf {
        if n == 0 {
            self.dir.join("observatory.log")
        } else {
            self.dir.join(format!("observatory.{n}.log"))
        }
    }

    pub fn log(&self, level: Level, message: &str) {
        let line = format!(
            "{} {} {}\n",
            now_iso(),
            level.label(),
            clean(message, MAX_LINE_CHARS)
        );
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

    pub fn info(&self, message: &str) {
        self.log(Level::Info, message);
    }

    pub fn warn(&self, message: &str) {
        self.log(Level::Warn, message);
    }

    pub fn error(&self, message: &str) {
        self.log(Level::Error, message);
    }

    /// Shifts `observatory.log` to `.1`, `.1` to `.2`, and drops the old `.2`.
    fn rotate(&self) {
        let _ = fs::remove_file(self.file(KEEP));
        for n in (0..KEEP).rev() {
            let _ = fs::rename(self.file(n), self.file(n + 1));
        }
    }

    /// An error the page caught (`window.onerror`, an unhandled rejection). At most
    /// [`UI_ERRORS_PER_MINUTE`] a minute are written; when a minute ends after some were
    /// dropped, one line says how many. Returns whether this one was written.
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
            self.warn(&format!(
                "ui: {report_dropped} more page errors were not logged (limit {UI_ERRORS_PER_MINUTE} a minute)"
            ));
        }
        if allowed {
            self.warn(&format!("ui error: {}", clean(message, UI_ERROR_CHARS)));
        }
        allowed
    }
}

// ---- The app-wide logger ------------------------------------------------------------------

static GLOBAL: OnceLock<Arc<Logger>> = OnceLock::new();

/// Makes `logger` the app's logger (for [`info`], [`command_error`] and the panic hook). Only
/// the first call counts.
pub fn install(logger: &Arc<Logger>) {
    let _ = GLOBAL.set(Arc::clone(logger));
}

pub fn global() -> Option<&'static Arc<Logger>> {
    GLOBAL.get()
}

pub fn info(message: &str) {
    if let Some(l) = global() {
        l.info(message);
    }
}

/// Logs a command's error before it goes back to the page, and passes it on unchanged.
pub fn logged<T>(command: &str, result: Result<T, String>) -> Result<T, String> {
    if let (Err(error), Some(l)) = (&result, global()) {
        l.error(&format!("command {command} failed: {error}"));
    }
    result
}

/// Writes panics to the log (then lets the previous hook run, which prints to stderr). The
/// line is written before the process unwinds or aborts.
pub fn install_panic_hook(logger: &Arc<Logger>) {
    let logger = Arc::clone(logger);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map_or_else(String::new, |l| format!(" at {}:{}", l.file(), l.line()));
        let payload = info.payload();
        let text = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".to_owned());
        let thread = std::thread::current();
        logger.error(&format!(
            "PANIC in thread {}{location}: {text}",
            thread.name().unwrap_or("unnamed")
        ));
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn each_line_has_a_utc_timestamp_a_level_and_the_message() {
        let dir = TempDir::new();
        let log = Logger::open(&dir.0).unwrap();
        log.info("started");
        log.error("broke");
        let text = read(&log.file(0));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        let (stamp, rest) = lines[0].split_once(' ').unwrap();
        assert!(stamp.ends_with('Z') && stamp.contains('T'), "{stamp}");
        assert_eq!(rest, "INFO started");
        assert!(lines[1].ends_with(" ERROR broke"), "{}", lines[1]);
        assert_eq!(log.dir(), dir.0.join("logs"));
    }

    #[test]
    fn a_message_cannot_fake_a_second_line_and_long_ones_are_cut() {
        let dir = TempDir::new();
        let log = Logger::open(&dir.0).unwrap();
        log.info("one\nINFO two\r\nthree");
        log.info(&"x".repeat(5000));
        let text = read(&log.file(0));
        assert_eq!(text.lines().count(), 2);
        assert!(
            text.lines()
                .next()
                .unwrap()
                .ends_with("INFO one INFO two  three")
        );
        assert!(text.lines().nth(1).unwrap().chars().count() < 700);
    }

    #[test]
    fn rotates_at_the_cap_and_keeps_two_older_files() {
        let dir = TempDir::new();
        let log = Logger::open_with_cap(&dir.0, 400).unwrap();
        for i in 0..40 {
            log.info(&format!("line number {i:02} with some padding text"));
        }
        for n in 0..=KEEP {
            let len = fs::metadata(log.file(n)).unwrap().len();
            assert!(len <= 400, "file {n} is {len} bytes");
        }
        assert!(
            !log.file(KEEP + 1).exists(),
            "only two older files are kept"
        );
        // Newest in observatory.log, older ones behind it, nothing duplicated.
        let all = format!(
            "{}{}{}",
            read(&log.file(2)),
            read(&log.file(1)),
            read(&log.file(0))
        );
        assert!(all.contains("line number 39"));
        assert!(
            !all.contains("line number 00"),
            "the oldest lines are dropped"
        );
        let numbers: Vec<u32> = all
            .lines()
            .filter_map(|l| l.rsplit(' ').nth(4)?.parse().ok())
            .collect();
        assert!(numbers.windows(2).all(|w| w[0] + 1 == w[1]), "{numbers:?}");
    }

    #[test]
    fn page_errors_are_limited_per_minute_and_length_capped() {
        let dir = TempDir::new();
        let log = Logger::open(&dir.0).unwrap();
        let written = (0..30)
            .filter(|i| log.ui_error(&format!("boom {i}")))
            .count();
        assert_eq!(written, UI_ERRORS_PER_MINUTE as usize);
        assert_eq!(read(&log.file(0)).lines().count(), written);
        let dir2 = TempDir::new();
        let log2 = Logger::open(&dir2.0).unwrap();
        assert!(log2.ui_error(&"y".repeat(10_000)));
        let line = read(&log2.file(0));
        assert!(line.contains("ui error: yyy"));
        assert!(line.chars().count() < 400, "{}", line.chars().count());
    }

    #[test]
    fn an_unwritable_log_never_fails_the_caller() {
        let dir = TempDir::new();
        let log = Logger::open(&dir.0).unwrap();
        fs::remove_dir_all(log.dir()).unwrap();
        log.info("nowhere to go");
    }
}
