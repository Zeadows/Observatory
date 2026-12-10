//! The permission commands: thin wrappers over [`super::service`]. They share the chat
//! service's engine and settings, so a change applies at the next tool call, even mid-reply.
//! Each returns the permission state (see `state` in the service), with `settings` inside for
//! the page to adopt. The contract is the "Stage S2b" section of
//! `docs/architecture/2026-12-09-phase2c-chat-contract.md`.

use super::service;
use crate::bridge_util::off_main;
use crate::chat::bridge::ChatState;
use serde_json::Value;
use tauri::State;

const TASK: &str = "The permissions task failed";

#[tauri::command]
pub async fn permissions_get(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
) -> Result<Value, String> {
    off_main(state.service(), "permissions_get", TASK, move |s| {
        service::state(&s, chat_id.as_deref())
    })
    .await
}

/// `target`: `"chat"` (this chat; `chatId` null = the next new chat) or `"default"`.
#[tauri::command]
pub async fn permission_set_profile(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
    profile: String,
    target: String,
) -> Result<Value, String> {
    off_main(state.service(), "permission_set_profile", TASK, move |s| {
        service::set_profile(&s, chat_id.as_deref(), &profile, &target)
    })
    .await
}

#[tauri::command]
pub async fn permission_set_ask(
    state: State<'_, ChatState>,
    ask: bool,
    chat_id: Option<String>,
) -> Result<Value, String> {
    off_main(state.service(), "permission_set_ask", TASK, move |s| {
        service::set_ask(&s, ask, chat_id.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn permission_rule_remove(
    state: State<'_, ChatState>,
    rule: Value,
    chat_id: Option<String>,
) -> Result<Value, String> {
    off_main(state.service(), "permission_rule_remove", TASK, move |s| {
        service::remove_rule(&s, &rule, chat_id.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn permission_rules_reset(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
) -> Result<Value, String> {
    off_main(state.service(), "permission_rules_reset", TASK, move |s| {
        service::reset_rules(&s, chat_id.as_deref())
    })
    .await
}

/// H2: how file changes are approved (`askEach`, `oncePerTask`, `allowInFolder`). Asking less
/// is confirmed natively first.
#[tauri::command]
pub async fn permission_set_edit_approval(
    state: State<'_, ChatState>,
    approval: String,
    chat_id: Option<String>,
) -> Result<Value, String> {
    off_main(
        state.service(),
        "permission_set_edit_approval",
        TASK,
        move |s| service::set_edit_approval(&s, &approval, chat_id.as_deref()),
    )
    .await
}

#[tauri::command]
pub async fn permission_command_rules(
    state: State<'_, ChatState>,
    expected: Value,
    rules: Value,
) -> Result<Value, String> {
    off_main(
        state.service(),
        "permission_command_rules",
        TASK,
        move |s| service::set_command_rules(&s, expected, rules),
    )
    .await
}

#[tauri::command]
pub async fn permission_set_mode(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
    mode: String,
    default: bool,
) -> Result<Value, String> {
    off_main(state.service(), "permission_set_mode", TASK, move |s| {
        service::set_mode(&s, chat_id.as_deref(), &mode, default)
    })
    .await
}

#[tauri::command]
pub async fn permission_revoke_test_trust(
    state: State<'_, ChatState>,
    project: String,
) -> Result<Value, String> {
    off_main(
        state.service(),
        "permission_revoke_test_trust",
        TASK,
        move |s| service::revoke_test_trust(&s, &project),
    )
    .await
}

#[tauri::command]
pub async fn chat_set_effort(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
    effort: String,
) -> Result<Value, String> {
    off_main(state.service(), "chat_set_effort", TASK, move |s| {
        use crate::dev::effort::{self, Effort};
        let level = if effort == "default" {
            None
        } else {
            Some(Effort::parse(&effort).ok_or("Choose Low, Medium, High or Use default.")?)
        };
        if let Some(chat) = &chat_id
            && s.chat_title(chat)?.is_none()
        {
            return Err("The chat no longer exists.".into());
        }
        let saved = s
            .settings_store()
            .update(|settings| effort::set_chat(settings, chat_id.as_deref(), level))
            .map_err(|e| e.to_string())?;
        Ok(crate::settings::service::public_with_refused(&saved))
    })
    .await
}
