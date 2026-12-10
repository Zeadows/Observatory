//! S8b: the update commands, thin wrappers over [`UpdateService`]. The page never calls the
//! updater plugin: it has no `updater:*` permission, only these. Every state change also
//! reaches the page as the `updates` event carrying the [`Status`]. The contract is the "S8b"
//! section of `docs/architecture/2026-12-09-phase2c-chat-contract.md`.

use super::service::{Status, UpdateService};
use crate::bridge_util::off_main;
use serde_json::Value;
use std::sync::Arc;
use tauri::State;
use tauri::ipc::Channel;

/// Managed state: the app's one update service.
pub struct UpdatesState(Arc<UpdateService>);

impl UpdatesState {
    pub fn new(service: Arc<UpdateService>) -> Self {
        Self(service)
    }

    pub fn service(&self) -> Arc<UpdateService> {
        Arc::clone(&self.0)
    }
}

const TASK: &str = "The update task failed";

#[tauri::command]
pub async fn updates_status(state: State<'_, UpdatesState>) -> Result<Status, String> {
    off_main(state.service(), "updates_status", TASK, |s| Ok(s.status())).await
}

/// "Check for updates now": one check, whatever the mode (the owner asked for it).
#[tauri::command]
pub async fn updates_check(state: State<'_, UpdatesState>) -> Result<Status, String> {
    off_main(state.service(), "updates_check", TASK, |s| s.check()).await
}

/// Downloads the update found by the last check, after the owner said yes.
#[tauri::command]
pub async fn updates_download(
    state: State<'_, UpdatesState>,
    on_progress: Channel<Value>,
) -> Result<Status, String> {
    off_main(state.service(), "updates_download", TASK, move |s| {
        s.download(|p| {
            let _ = on_progress.send(p);
        })
    })
    .await
}

#[tauri::command]
pub async fn updates_cancel(state: State<'_, UpdatesState>) -> Result<bool, String> {
    off_main(state.service(), "updates_cancel", TASK, |s| Ok(s.cancel())).await
}

/// "Restart and update": closes Observatory in an orderly way and runs the downloaded installer
/// in update mode (it starts Observatory again when it is done).
#[tauri::command]
pub async fn updates_install(state: State<'_, UpdatesState>) -> Result<Status, String> {
    off_main(state.service(), "updates_install", TASK, |s| s.install()).await
}
