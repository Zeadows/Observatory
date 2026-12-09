//! The Developer settings page's Tauri commands (allowed folders, browse, attach from folders):
//! thin wrappers over [`crate::dev::service`]. They share the chat service's stores (settings,
//! uploads), so a change applies from the next message.
//!
//! Every command runs off the main thread and logs its error (never any message or file
//! content: the errors are refusals and file names). The contract is
//! `docs/architecture/2026-12-09-phase2c-chat-contract.md` (section 2d-3/4).

use crate::bridge_util::off_main;
use crate::chat::bridge::ChatState;
use crate::dev::service as dev_service;
use serde_json::Value;
use tauri::State;
use tauri::ipc::Response;

const TASK: &str = "The task failed";

/// A new workspace folder widens what the model may read, so it needs the owner's native
/// confirmation first (S2b, 03 F4); a folder already listed adds nothing and asks nothing.
#[tauri::command]
pub async fn dev_folder_add(state: State<'_, ChatState>, folder: Value) -> Result<Value, String> {
    off_main(state.service(), "dev_folder_add", TASK, move |c| {
        crate::permissions::service::add_folder(&c.permissions(), &c.settings_store(), &folder)
    })
    .await
}

#[tauri::command]
pub async fn dev_folder_remove(
    state: State<'_, ChatState>,
    folder: Value,
) -> Result<Value, String> {
    off_main(state.service(), "dev_folder_remove", TASK, move |c| {
        dev_service::folder_remove(&c.settings_store(), &folder)
    })
    .await
}

// S2b (review F12): `dev_browse`, `dev_attach` and `dev_pdf_bytes` do not check the chat's
// profile, on purpose. They are owner-driven UI actions ("Attach from folders"), not model
// tools: no model output can call them, and what they return goes into the composer as an
// attachment the owner sees and sends (it reaches the model only as a normal attachment, the
// same as a file dropped in). They stay inside the workspace folders with the same checked,
// link-refusing reads as the tools. The permission engine governs what the MODEL may run.
#[tauri::command]
pub async fn dev_browse(
    state: State<'_, ChatState>,
    path: Option<String>,
) -> Result<Value, String> {
    off_main(state.service(), "dev_browse", TASK, move |c| {
        dev_service::browse(&c.settings_store(), path.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn dev_attach(state: State<'_, ChatState>, file: Value) -> Result<Value, String> {
    off_main(state.service(), "dev_attach", TASK, move |c| {
        dev_service::attach(&c.settings_store(), c.uploads(), &file)
    })
    .await
}

/// A PDF's bytes for the page to read its text (raw bytes, not JSON).
#[tauri::command]
pub async fn dev_pdf_bytes(state: State<'_, ChatState>, path: String) -> Result<Response, String> {
    off_main(state.service(), "dev_pdf_bytes", TASK, move |c| {
        dev_service::pdf_bytes(&c.settings_store(), &path)
    })
    .await
    .map(Response::new)
}
