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
use tauri::{AppHandle, State};

/// Managed state: the one settings service of the app.
pub struct SettingsState(Arc<SettingsService>);

impl SettingsState {
    /// Settings in `store` (shared with the chat service); Ollama through `client`; S12b: theme
    /// and profile files through `files`.
    pub fn with_files(
        store: Arc<SettingsStore>,
        client: OllamaClient,
        files: crate::settings::appearance::Files,
    ) -> Self {
        Self(Arc::new(
            SettingsService::new(store, client).with_files(files),
        ))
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
pub async fn remote_ollama_save(
    app: AppHandle,
    state: State<'_, SettingsState>,
    config: Value,
) -> Result<Value, String> {
    off_main(state.service(), "remote_ollama_save", TASK, move |s| {
        use crate::permissions::confirm::{Confirmer, NativeConfirmer};
        let confirmer = NativeConfirmer::new(app);
        s.save_remote_ollama(&config, |prompt| confirmer.confirm(prompt))
    })
    .await
}

/// Stage 7: the same for a server that speaks the OpenAI chat API.
#[tauri::command]
pub async fn compatible_server_save(
    app: AppHandle,
    state: State<'_, SettingsState>,
    config: Value,
) -> Result<Value, String> {
    off_main(state.service(), "compatible_server_save", TASK, move |s| {
        use crate::permissions::confirm::{Confirmer, NativeConfirmer};
        let confirmer = NativeConfirmer::new(app);
        s.save_compatible_server(&config, |prompt| confirmer.confirm(prompt))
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
    app: tauri::AppHandle,
    state: State<'_, SettingsState>,
    name: String,
) -> Result<Value, String> {
    let library = crate::models::bridge::library(&app).ok();
    off_main(state.service(), "models_details", TASK, move |s| {
        let details = s.model_details(&name)?;
        if let Some((library, max)) = library.as_ref().zip(details["maxContext"].as_u64()) {
            library.remember_fit_limit(&name, max);
        }
        Ok(details)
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
                format!("{name} was unloaded from memory"),
            );
        }
        Ok(unloaded)
    })
    .await
}

// ---- S12b: profiles and theme or profile files ------------------------------------------

/// The built-in profiles: `{ builtIn: [...] }`.
#[tauri::command]
pub async fn appearance_profiles(state: State<'_, SettingsState>) -> Result<Value, String> {
    off_main(state.service(), "appearance_profiles", TASK, |s| {
        Ok(s.profiles())
    })
    .await
}

/// What a profile would change, and how to undo it. Saves nothing.
#[tauri::command]
pub async fn appearance_profile_preview(
    state: State<'_, SettingsState>,
    profile: Value,
) -> Result<Value, String> {
    off_main(
        state.service(),
        "appearance_profile_preview",
        TASK,
        move |s| s.profile_preview(&profile),
    )
    .await
}

/// Applies a profile through the normal settings checks; returns `{ settings, changes, undo }`.
#[tauri::command]
pub async fn appearance_profile_apply(
    state: State<'_, SettingsState>,
    profile: Value,
) -> Result<Value, String> {
    off_main(
        state.service(),
        "appearance_profile_apply",
        TASK,
        move |s| s.profile_apply(&profile),
    )
    .await
}

/// Saves a theme or a profile as a file in a folder chosen in the system dialog (Rust only).
#[tauri::command]
pub async fn appearance_export(
    state: State<'_, SettingsState>,
    kind: String,
    item: Value,
) -> Result<Value, String> {
    off_main(state.service(), "appearance_export", TASK, move |s| {
        s.file_export(&kind, &item)
    })
    .await
}

/// Opens a theme or profile file chosen in the system dialog (Rust only), checked.
#[tauri::command]
pub async fn appearance_import(
    state: State<'_, SettingsState>,
    kind: String,
) -> Result<Value, String> {
    off_main(state.service(), "appearance_import", TASK, move |s| {
        s.file_import(&kind)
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
