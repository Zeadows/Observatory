//! Diagnostics commands: the page reports its own errors into the local log (`log_ui_error`)
//! and asks where the log lives (`app_info`, shown on the Settings page).

use crate::applog::Logger;
use serde::Serialize;
use std::sync::Arc;
use tauri::State;

/// Managed state: the app's version and its log folder.
pub struct AppInfo {
    pub version: &'static str,
    pub log_dir: String,
}

#[derive(Serialize)]
pub struct AppInfoDto {
    version: &'static str,
    /// The folder holding `observatory.log` (and the two older files).
    log_dir: String,
}

#[tauri::command]
pub fn app_info(info: State<'_, AppInfo>) -> AppInfoDto {
    AppInfoDto {
        version: info.version,
        log_dir: info.log_dir.clone(),
    }
}

/// An error the page caught. Rate limited and length capped by the logger.
#[tauri::command]
pub fn log_ui_error(logger: State<'_, Arc<Logger>>, message: String) {
    logger.ui_error(&message);
}
