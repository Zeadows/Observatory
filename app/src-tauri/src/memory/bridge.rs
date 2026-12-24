//! The commands for memory: thin wrappers, off the main thread. The page never sends a path:
//! files and folders are chosen in the system dialog, in Rust.

use crate::bridge_util::off_main;
use crate::chat::bridge::ChatState;
use crate::chat::service::NoteInput;
use serde_json::Value;
use tauri::State;

const TASK: &str = "The memory task failed";

#[tauri::command]
pub async fn memory_list(state: State<'_, ChatState>) -> Result<Value, String> {
    off_main(state.service(), "memory_list", TASK, |s| s.memory_list()).await
}

/// Where "Remember this" may save in a chat (`null`: the next new chat).
#[tauri::command]
pub async fn memory_targets(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
) -> Result<Value, String> {
    off_main(state.service(), "memory_targets", TASK, move |s| {
        s.memory_targets(chat_id.as_deref())
    })
    .await
}

/// Saves a new note (no `id`) or an edited one.
#[tauri::command]
pub async fn memory_save(state: State<'_, ChatState>, note: NoteInput) -> Result<Value, String> {
    off_main(state.service(), "memory_save", TASK, move |s| {
        s.memory_save(&note)
    })
    .await
}

#[tauri::command]
pub async fn memory_pin(
    state: State<'_, ChatState>,
    scope: String,
    id: String,
    pinned: bool,
) -> Result<(), String> {
    off_main(state.service(), "memory_pin", TASK, move |s| {
        s.memory_pin(&scope, &id, pinned)
    })
    .await
}

#[tauri::command]
pub async fn memory_delete(
    state: State<'_, ChatState>,
    scope: String,
    id: String,
) -> Result<(), String> {
    off_main(state.service(), "memory_delete", TASK, move |s| {
        s.memory_delete(&scope, &id)
    })
    .await
}

/// Deletes every note of a scope, or of all of them (`null`). Returns how many.
#[tauri::command]
pub async fn memory_forget(
    state: State<'_, ChatState>,
    scope: Option<String>,
) -> Result<usize, String> {
    off_main(state.service(), "memory_forget", TASK, move |s| {
        s.memory_forget(scope.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn memory_export(state: State<'_, ChatState>, scope: String) -> Result<Value, String> {
    off_main(state.service(), "memory_export", TASK, move |s| {
        s.memory_export(&scope)
    })
    .await
}

/// Reads a file I choose and returns its notes to be looked at. Nothing is saved until it is
/// called again with the `id` that came with them (`confirm`).
#[tauri::command]
pub async fn memory_import(
    state: State<'_, ChatState>,
    scope: String,
    confirm: Option<String>,
) -> Result<Value, String> {
    off_main(state.service(), "memory_import", TASK, move |s| {
        s.memory_import(&scope, confirm.as_deref())
    })
    .await
}
