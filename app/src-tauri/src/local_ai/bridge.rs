//! S8a: the Local AI control's and the setup's Tauri commands, thin wrappers over
//! [`LocalAiService`]. The contract is `docs/architecture/2026-12-09-phase2c-chat-contract.md`
//! (section S8a).
//!
//! State changes also reach the page as a `local-ai` event carrying the [`Status`], so the top
//! bar, Settings and the setup show the same state without asking again.

use super::service::LocalAiService;
use super::supervisor::Status;
use crate::bridge_util::off_main;
use serde_json::Value;
use std::sync::Arc;
use tauri::State;
use tauri::ipc::Channel;

/// Managed state: the one Local AI service of the app.
pub struct LocalAiState(Arc<LocalAiService>);

impl LocalAiState {
    pub fn new(service: Arc<LocalAiService>) -> Self {
        Self(service)
    }

    pub fn service(&self) -> Arc<LocalAiService> {
        Arc::clone(&self.0)
    }
}

const TASK: &str = "The Local AI task failed";

#[tauri::command]
pub async fn local_ai_status(state: State<'_, LocalAiState>) -> Result<Status, String> {
    off_main(state.service(), "local_ai_status", TASK, |s| Ok(s.status())).await
}

#[tauri::command]
pub async fn local_ai_start(state: State<'_, LocalAiState>) -> Result<Status, String> {
    off_main(state.service(), "local_ai_start", TASK, |s| Ok(s.start())).await
}

#[tauri::command]
pub async fn local_ai_stop(state: State<'_, LocalAiState>) -> Result<Status, String> {
    off_main(state.service(), "local_ai_stop", TASK, |s| Ok(s.stop())).await
}

#[tauri::command]
pub async fn setup_check(state: State<'_, LocalAiState>) -> Result<Value, String> {
    off_main(state.service(), "setup_check", TASK, |s| Ok(s.check())).await
}

/// Downloads a model through Ollama after the owner pressed the labelled Download button.
/// `name` is an Ollama name or a Hugging Face link (checked strictly); `expected_bytes` is the
/// curated list's size, checked against the free space first.
#[tauri::command]
pub async fn models_pull(
    state: State<'_, LocalAiState>,
    name: String,
    expected_bytes: Option<u64>,
    require_disk_check: Option<bool>,
    on_progress: Channel<Value>,
) -> Result<Value, String> {
    off_main(state.service(), "models_pull", TASK, move |s| {
        let progress = |p| {
            let _ = on_progress.send(p);
        };
        if require_disk_check == Some(true) {
            s.pull_with_disk_check(&name, expected_bytes, true, progress)
        } else {
            s.pull(&name, expected_bytes, progress)
        }
    })
    .await
}

#[tauri::command]
pub async fn models_pull_cancel(state: State<'_, LocalAiState>) -> Result<bool, String> {
    off_main(state.service(), "models_pull_cancel", TASK, |s| {
        Ok(s.cancel_pull())
    })
    .await
}

/// S8b: the one-click Ollama install, after the owner pressed the labelled button. Progress
/// (`{phase, received, total}`) goes to `on_progress`.
#[tauri::command]
pub async fn ollama_install(
    state: State<'_, LocalAiState>,
    on_progress: Channel<Value>,
) -> Result<Value, String> {
    off_main(state.service(), "ollama_install", TASK, move |s| {
        s.install_ollama(|p| {
            let _ = on_progress.send(p);
        })
    })
    .await
}

#[tauri::command]
pub async fn ollama_install_cancel(state: State<'_, LocalAiState>) -> Result<bool, String> {
    off_main(state.service(), "ollama_install_cancel", TASK, |s| {
        Ok(s.cancel_install())
    })
    .await
}

/// S8b: "Allow an unsigned Ollama". On needs the native confirmation (a raise in the permission
/// engine); off applies at once. Returns the app's settings.
#[tauri::command]
pub async fn local_ai_allow_unsigned(
    chat: State<'_, crate::chat::bridge::ChatState>,
    allow: bool,
) -> Result<Value, String> {
    off_main(chat.service(), "local_ai_allow_unsigned", TASK, move |s| {
        crate::permissions::service::set_allow_unsigned_ollama(
            &s.permissions(),
            &s.settings_store(),
            allow,
        )
    })
    .await
}
