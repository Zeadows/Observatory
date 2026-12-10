//! Diagnostics commands: the page reports its own errors into the local log (`log_ui_error`),
//! asks where the log lives (`app_info`, shown on the Settings page) and saves a cleaned copy of
//! the log for sharing (`diag_export`).

use crate::applog::Logger;
use crate::bridge_util::blocking;
use crate::paths::AppPaths;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::State;

/// Managed state: the app's version, its log folder and where a diagnostics export goes.
pub struct AppInfo {
    pub version: &'static str,
    pub log_dir: String,
    /// The data folder, named (aliased) in the export's header.
    pub data_dir: PathBuf,
    /// [`AppPaths::exports`], the same folder chat exports use.
    pub exports: PathBuf,
}

impl AppInfo {
    pub fn new(logger: &Logger, paths: &AppPaths) -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION"),
            log_dir: logger.dir().display().to_string(),
            data_dir: paths.data.clone(),
            exports: paths.exports.clone(),
        }
    }
}

/// S9: the system Observatory runs on, for the page's wording (`windows`, `linux` or `macos`).
pub const PLATFORM: &str = if cfg!(windows) {
    "windows"
} else if cfg!(target_os = "linux") {
    "linux"
} else {
    "macos"
};

#[derive(Serialize)]
pub struct AppInfoDto {
    version: &'static str,
    /// The folder holding `observatory.log` (and the two older files).
    log_dir: String,
    /// S9: [`PLATFORM`].
    platform: &'static str,
}

#[tauri::command]
pub fn app_info(info: State<'_, AppInfo>) -> AppInfoDto {
    AppInfoDto {
        version: info.version,
        log_dir: info.log_dir.clone(),
        platform: PLATFORM,
    }
}

/// An error the page caught. Rate limited, length capped and reduced to its type and script
/// location by the logger.
#[tauri::command]
pub fn log_ui_error(logger: State<'_, Arc<Logger>>, message: String) {
    logger.ui_error(&message);
}

/// Writes a diagnostics file (app details plus the log, redacted again) into the exports folder.
/// Returns `{ path, folder, name, bytes }`.
pub fn export_diagnostics(
    logger: &Logger,
    version: &str,
    data_dir: &Path,
    exports: &Path,
) -> Result<Value, String> {
    let r = logger.redactor();
    let header = [
        ("version", version.to_owned()),
        (
            "os",
            format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        ),
        ("data_dir", r.path(data_dir, false)),
        ("log_dir", r.path(logger.dir(), false)),
        ("verbose_logging", logger.verbose().to_string()),
    ];
    let path = logger.export(exports, &header)?;
    let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
    Ok(json!({
        "path": path.display().to_string(),
        "folder": exports.display().to_string(),
        "name": path.file_name().map(|n| n.to_string_lossy().into_owned()),
        "bytes": bytes,
    }))
}

/// S5: the in-session event log after `since` (all when absent), with how many were dropped.
/// Events carry no message content (see `events.rs`).
#[tauri::command]
pub fn diag_events(since: Option<u64>) -> Value {
    let log = crate::events::global();
    let (events, dropped) = log.list(since);
    json!({ "events": events, "dropped": dropped, "capacity": log.capacity() })
}

#[tauri::command]
pub async fn diag_export(
    logger: State<'_, Arc<Logger>>,
    info: State<'_, AppInfo>,
) -> Result<Value, String> {
    let logger = Arc::clone(&logger);
    let (version, data_dir, exports) = (info.version, info.data_dir.clone(), info.exports.clone());
    blocking("diag_export", "The diagnostics export failed", move || {
        export_diagnostics(&logger, version, &data_dir, &exports)
    })
    .await
}
