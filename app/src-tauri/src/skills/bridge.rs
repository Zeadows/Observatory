//! The Skills settings page's Tauri commands: thin wrappers over [`SkillsService`]. They share
//! the chat service's stores (skills folder, audit log, settings), so a change applies from the
//! next message. Developer mode's commands are in [`crate::dev::bridge`].
//!
//! Every command runs off the main thread and logs its error (never any skill, message or file
//! content: the errors are refusals and file names). The contract is
//! `docs/architecture/2026-12-09-phase2c-chat-contract.md` (section 2d-3/4).

use crate::bridge_util::off_main;
use crate::chat::bridge::ChatState;
use crate::chat::service::ChatService;
use crate::skills::service::SkillsService;
use serde_json::Value;
use tauri::State;

const TASK: &str = "The task failed";

fn skills(chat: &ChatService) -> SkillsService {
    let (store, audit) = chat.skills_parts();
    SkillsService::new(store, audit, chat.settings_store(), chat.client())
}

#[tauri::command]
pub async fn skills_list(state: State<'_, ChatState>) -> Result<Value, String> {
    off_main(state.service(), "skills_list", TASK, |c| skills(&c).list()).await
}

#[tauri::command]
pub async fn skills_audit(state: State<'_, ChatState>) -> Result<Value, String> {
    off_main(state.service(), "skills_audit", TASK, |c| {
        Ok(skills(&c).audit())
    })
    .await
}

#[tauri::command]
pub async fn skills_switch(state: State<'_, ChatState>, change: Value) -> Result<Value, String> {
    off_main(state.service(), "skills_switch", TASK, move |c| {
        skills(&c).switch(&change)
    })
    .await
}

#[tauri::command]
pub async fn skills_save(state: State<'_, ChatState>, skill: Value) -> Result<Value, String> {
    off_main(state.service(), "skills_save", TASK, move |c| {
        skills(&c).save(&skill)
    })
    .await
}

#[tauri::command]
pub async fn skills_delete(state: State<'_, ChatState>, request: Value) -> Result<Value, String> {
    off_main(state.service(), "skills_delete", TASK, move |c| {
        skills(&c).delete(&request)
    })
    .await
}

#[tauri::command]
pub async fn skills_core(state: State<'_, ChatState>, core: Value) -> Result<Value, String> {
    off_main(state.service(), "skills_core", TASK, move |c| {
        skills(&c).core(&core)
    })
    .await
}
