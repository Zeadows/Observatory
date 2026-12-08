//! The Skills and Developer settings pages' Tauri commands: thin wrappers over
//! [`SkillsService`] and [`crate::dev_service`]. They share the chat service's stores (skills
//! folder, audit log, settings, uploads), so a change applies from the next message.
//!
//! Every command runs off the main thread and logs its error (never any skill, message or file
//! content: the errors are refusals and file names). The contract is
//! `docs/architecture/2026-12-09-phase2c-chat-contract.md` (section 2d-3/4).

use crate::applog;
use crate::chat_bridge::ChatState;
use crate::chat_service::ChatService;
use crate::dev_service;
use crate::skills_service::SkillsService;
use serde_json::Value;
use std::sync::Arc;
use tauri::State;
use tauri::ipc::Response;

async fn off_main<T: Send + 'static>(
    state: &State<'_, ChatState>,
    command: &'static str,
    f: impl FnOnce(Arc<ChatService>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let service = state.service();
    let result = tauri::async_runtime::spawn_blocking(move || f(service))
        .await
        .map_err(|e| format!("The task failed: {e}"))
        .and_then(|r| r);
    applog::logged(command, result)
}

fn skills(chat: &ChatService) -> SkillsService {
    let (store, audit) = chat.skills_parts();
    SkillsService::new(store, audit, chat.settings_store(), chat.client())
}

#[tauri::command]
pub async fn skills_list(state: State<'_, ChatState>) -> Result<Value, String> {
    off_main(&state, "skills_list", |c| skills(&c).list()).await
}

#[tauri::command]
pub async fn skills_audit(state: State<'_, ChatState>) -> Result<Value, String> {
    off_main(&state, "skills_audit", |c| Ok(skills(&c).audit())).await
}

#[tauri::command]
pub async fn skills_switch(state: State<'_, ChatState>, change: Value) -> Result<Value, String> {
    off_main(&state, "skills_switch", move |c| skills(&c).switch(&change)).await
}

#[tauri::command]
pub async fn skills_save(state: State<'_, ChatState>, skill: Value) -> Result<Value, String> {
    off_main(&state, "skills_save", move |c| skills(&c).save(&skill)).await
}

#[tauri::command]
pub async fn skills_delete(state: State<'_, ChatState>, request: Value) -> Result<Value, String> {
    off_main(&state, "skills_delete", move |c| {
        skills(&c).delete(&request)
    })
    .await
}

#[tauri::command]
pub async fn skills_core(state: State<'_, ChatState>, core: Value) -> Result<Value, String> {
    off_main(&state, "skills_core", move |c| skills(&c).core(&core)).await
}

#[tauri::command]
pub async fn dev_folder_add(state: State<'_, ChatState>, folder: Value) -> Result<Value, String> {
    off_main(&state, "dev_folder_add", move |c| {
        dev_service::folder_add(&c.settings_store(), &folder)
    })
    .await
}

#[tauri::command]
pub async fn dev_folder_remove(
    state: State<'_, ChatState>,
    folder: Value,
) -> Result<Value, String> {
    off_main(&state, "dev_folder_remove", move |c| {
        dev_service::folder_remove(&c.settings_store(), &folder)
    })
    .await
}

#[tauri::command]
pub async fn dev_browse(
    state: State<'_, ChatState>,
    path: Option<String>,
) -> Result<Value, String> {
    off_main(&state, "dev_browse", move |c| {
        dev_service::browse(&c.settings_store(), path.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn dev_attach(state: State<'_, ChatState>, file: Value) -> Result<Value, String> {
    off_main(&state, "dev_attach", move |c| {
        dev_service::attach(&c.settings_store(), c.uploads(), &file)
    })
    .await
}

/// A PDF's bytes for the page to read its text (raw bytes, not JSON).
#[tauri::command]
pub async fn dev_pdf_bytes(state: State<'_, ChatState>, path: String) -> Result<Response, String> {
    off_main(&state, "dev_pdf_bytes", move |c| {
        dev_service::pdf_bytes(&c.settings_store(), &path)
    })
    .await
    .map(Response::new)
}
