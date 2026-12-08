//! The Settings page's Tauri commands (and `open_external` for links in replies): thin
//! wrappers over [`SettingsService`] and [`crate::external`].
//!
//! Every command runs off the main thread (they touch the disk or Ollama). Errors reach the
//! page as a rejected promise carrying a plain-English string. The contract is
//! `docs/architecture/2026-12-09-phase2c-chat-contract.md` (section 2d-1).

use crate::applog;
use crate::external;
use crate::settings_service::SettingsService;
use observatory_chats::SettingsStore;
use observatory_ollama::OllamaClient;
use serde_json::Value;
use std::sync::Arc;
use tauri::State;

/// Managed state: the one settings service of the app.
pub struct SettingsState(Arc<SettingsService>);

impl SettingsState {
    /// Settings in `store` (shared with the chat service); Ollama through `client`.
    pub fn new(store: Arc<SettingsStore>, client: OllamaClient) -> Self {
        Self(Arc::new(SettingsService::new(store, client)))
    }
}

/// Runs `f` on a blocking thread so a slow disk or Ollama never stalls the window. An error
/// is logged (with the command's name) before it goes back to the page.
async fn off_main<T: Send + 'static>(
    state: &State<'_, SettingsState>,
    command: &'static str,
    f: impl FnOnce(Arc<SettingsService>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let service = Arc::clone(&state.0);
    let result = tauri::async_runtime::spawn_blocking(move || f(service))
        .await
        .map_err(|e| format!("The settings task failed: {e}"))
        .and_then(|r| r);
    applog::logged(command, result)
}

#[tauri::command]
pub async fn settings_get(state: State<'_, SettingsState>) -> Result<Value, String> {
    off_main(&state, "settings_get", |s| s.get()).await
}

#[tauri::command]
pub async fn settings_save(
    state: State<'_, SettingsState>,
    changes: Value,
) -> Result<Value, String> {
    off_main(&state, "settings_save", move |s| s.save(&changes)).await
}

#[tauri::command]
pub async fn settings_save_model(
    state: State<'_, SettingsState>,
    prefs: Value,
) -> Result<Value, String> {
    off_main(&state, "settings_save_model", move |s| s.save_model(&prefs)).await
}

#[tauri::command]
pub async fn models_details(
    state: State<'_, SettingsState>,
    name: String,
) -> Result<Value, String> {
    off_main(&state, "models_details", move |s| s.model_details(&name)).await
}

#[tauri::command]
pub async fn models_loaded(state: State<'_, SettingsState>) -> Result<Value, String> {
    off_main(&state, "models_loaded", |s| s.loaded()).await
}

#[tauri::command]
pub async fn models_unload(state: State<'_, SettingsState>, name: String) -> Result<bool, String> {
    off_main(&state, "models_unload", move |s| s.unload(&name)).await
}

/// Opens a link from a reply in the default browser, after strict checks.
#[tauri::command]
pub async fn open_external(url: String) -> Result<(), String> {
    let result = tauri::async_runtime::spawn_blocking(move || external::open_external(&url))
        .await
        .map_err(|e| format!("Could not open the link: {e}"))
        .and_then(|r| r);
    applog::logged("open_external", result)
}
