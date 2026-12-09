//! The Settings page's Tauri commands (and `open_external` for links in replies): thin
//! wrappers over [`SettingsService`] and [`crate::external`].
//!
//! Every command runs off the main thread (they touch the disk or Ollama). Errors reach the
//! page as a rejected promise carrying a plain-English string. The contract is
//! `docs/architecture/2026-12-09-phase2c-chat-contract.md` (section 2d-1).

use crate::bridge_util::{blocking, off_main};
use crate::external;
use crate::settings::service::SettingsService;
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

    fn service(&self) -> Arc<SettingsService> {
        Arc::clone(&self.0)
    }
}

const TASK: &str = "The settings task failed";

#[tauri::command]
pub async fn settings_get(state: State<'_, SettingsState>) -> Result<Value, String> {
    off_main(state.service(), "settings_get", TASK, |s| s.get()).await
}

#[tauri::command]
pub async fn settings_save(
    state: State<'_, SettingsState>,
    changes: Value,
) -> Result<Value, String> {
    off_main(state.service(), "settings_save", TASK, move |s| {
        s.save(&changes)
    })
    .await
}

#[tauri::command]
pub async fn settings_save_model(
    state: State<'_, SettingsState>,
    prefs: Value,
) -> Result<Value, String> {
    off_main(state.service(), "settings_save_model", TASK, move |s| {
        s.save_model(&prefs)
    })
    .await
}

#[tauri::command]
pub async fn models_details(
    state: State<'_, SettingsState>,
    name: String,
) -> Result<Value, String> {
    off_main(state.service(), "models_details", TASK, move |s| {
        s.model_details(&name)
    })
    .await
}

#[tauri::command]
pub async fn models_loaded(state: State<'_, SettingsState>) -> Result<Value, String> {
    off_main(state.service(), "models_loaded", TASK, |s| s.loaded()).await
}

#[tauri::command]
pub async fn models_unload(state: State<'_, SettingsState>, name: String) -> Result<bool, String> {
    off_main(state.service(), "models_unload", TASK, move |s| {
        let unloaded = s.unload(&name)?;
        // S5: the event log (the name was checked by `unload`).
        if unloaded {
            crate::events::global().record(
                crate::events::EventKind::ModelUnload,
                format!("{name} was unloaded from memory (Monitor › Loaded models)"),
            );
        }
        Ok(unloaded)
    })
    .await
}

/// Opens a link from a reply in the default browser, after strict checks.
#[tauri::command]
pub async fn open_external(url: String) -> Result<(), String> {
    blocking("open_external", "Could not open the link", move || {
        external::open_external(&url)
    })
    .await
}
