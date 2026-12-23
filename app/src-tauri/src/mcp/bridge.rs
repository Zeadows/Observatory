//! The plug-in commands: thin wrappers over [`super::service`]. Each returns the plug-in state
//! for the page. The contract is the "Stage D20" section of
//! `docs/architecture/2026-12-09-phase2c-chat-contract.md`.

use super::service;
use crate::bridge_util::off_main;
use crate::chat::bridge::ChatState;
use serde_json::Value;
use tauri::State;

const TASK: &str = "The plug-in task failed";

#[tauri::command]
pub async fn mcp_get(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
) -> Result<Value, String> {
    off_main(state.service(), "mcp_get", TASK, move |s| {
        service::state(&s, chat_id.as_deref())
    })
    .await
}

/// `kind`: `program`, `script` or `folder`. The system's own window; the page sends no path.
#[tauri::command]
pub async fn mcp_pick(state: State<'_, ChatState>, kind: String) -> Result<Value, String> {
    off_main(state.service(), "mcp_pick", TASK, move |s| {
        service::pick(&s, &kind)
    })
    .await
}

#[tauri::command]
pub async fn mcp_save(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
    plugin: Value,
) -> Result<Value, String> {
    off_main(state.service(), "mcp_save", TASK, move |s| {
        service::save(&s, chat_id.as_deref(), &plugin)
    })
    .await
}

#[tauri::command]
pub async fn mcp_action(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
    id: String,
    action: String,
) -> Result<Value, String> {
    off_main(state.service(), "mcp_action", TASK, move |s| {
        service::action(&s, chat_id.as_deref(), &id, &action)
    })
    .await
}

/// Everything the model is sent about one tool.
#[tauri::command]
pub async fn mcp_tool_definition(
    state: State<'_, ChatState>,
    id: String,
    tool: String,
) -> Result<Value, String> {
    off_main(state.service(), "mcp_tool_definition", TASK, move |s| {
        service::definition(&s, &id, &tool)
    })
    .await
}

#[tauri::command]
pub async fn mcp_set_tool(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
    id: String,
    tool: String,
    setting: Option<String>,
    kind: Option<String>,
    fingerprint: Option<String>,
) -> Result<Value, String> {
    off_main(state.service(), "mcp_set_tool", TASK, move |s| {
        service::set_tool(
            &s,
            chat_id.as_deref(),
            &id,
            &tool,
            setting.as_deref(),
            kind.as_deref(),
            fingerprint.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub async fn mcp_set_chat(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
    id: String,
    on: bool,
) -> Result<Value, String> {
    off_main(state.service(), "mcp_set_chat", TASK, move |s| {
        service::set_chat(&s, chat_id.as_deref(), &id, on)
    })
    .await
}
