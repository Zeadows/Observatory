//! The Chat page's Tauri commands: thin wrappers over [`ChatService`].
//!
//! Every command runs off the main thread (they touch the disk or Ollama). Errors reach the
//! page as a rejected promise carrying a plain-English string. Turn events go to the page
//! through the `onEvent` channel passed to `chat_send`, `chat_edit` and `chat_regenerate`.
//! The contract is `docs/architecture/2026-12-09-phase2c-chat-contract.md`.

use crate::applog::{self, Logger};
use crate::chat_service::{ChatService, ModelsReply, Sink, SummaryDto};
use observatory_chats::{ChatStore, SettingsStore};
use observatory_ollama::{OllamaClient, StreamConfig};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use tauri::State;
use tauri::ipc::Channel;

/// Managed state: the one chat service of the app.
pub struct ChatState(Arc<ChatService>);

impl ChatState {
    /// Opens (creating if needed) `<data_dir>/chats` and talks to Ollama through `client`
    /// (the app passes the one for 127.0.0.1:11434). Replies follow `settings` (shared with the
    /// Settings page); turns are logged to `log`.
    pub fn open(
        data_dir: &Path,
        settings: Arc<SettingsStore>,
        client: OllamaClient,
        log: Arc<Logger>,
    ) -> Result<Self, String> {
        let store = ChatStore::open(data_dir).map_err(|e| e.to_string())?;
        let service =
            ChatService::new(store, settings, client, StreamConfig::default()).with_logger(log);
        // LOCAL's start-up clean-up: attached a day ago and never sent. Not fatal.
        let _ = service.uploads().clean_unsent();
        // The skills folder starts with LOCAL's starter skills (only when it does not exist).
        if let Err(e) = crate::skills_store::seed_starters(&data_dir.join("skills")) {
            applog::info(&format!(
                "skills: could not create the starter skills ({e})"
            ));
        }
        Ok(Self(Arc::new(service)))
    }

    /// The service, for the upload commands (they share its upload store).
    pub(crate) fn service(&self) -> Arc<ChatService> {
        Arc::clone(&self.0)
    }
}

/// Runs `f` on a blocking thread so a slow disk or Ollama never stalls the window. An error
/// is logged (with the command's name) before it goes back to the page.
async fn off_main<T: Send + 'static>(
    state: &State<'_, ChatState>,
    command: &'static str,
    f: impl FnOnce(Arc<ChatService>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let service = Arc::clone(&state.0);
    let result = tauri::async_runtime::spawn_blocking(move || f(service))
        .await
        .map_err(|e| format!("The chat task failed: {e}"))
        .and_then(|r| r);
    applog::logged(command, result)
}

fn sink(channel: Channel<Value>) -> Sink {
    // A closed page is not a reason to stop the reply: it is still saved.
    Box::new(move |event| {
        let _ = channel.send(event);
    })
}

#[tauri::command]
pub async fn chat_models(state: State<'_, ChatState>) -> Result<ModelsReply, String> {
    off_main(&state, "chat_models", |s| Ok(s.models())).await
}

#[tauri::command]
pub async fn chats_list(
    state: State<'_, ChatState>,
    query: Option<String>,
) -> Result<Vec<SummaryDto>, String> {
    off_main(&state, "chats_list", move |s| s.list(query.as_deref())).await
}

#[tauri::command]
pub async fn chat_get(state: State<'_, ChatState>, id: String) -> Result<Value, String> {
    off_main(&state, "chat_get", move |s| s.get(&id)).await
}

#[tauri::command]
pub async fn chat_create(state: State<'_, ChatState>, model: String) -> Result<Value, String> {
    off_main(&state, "chat_create", move |s| s.create(&model)).await
}

#[tauri::command]
pub async fn chat_rename(
    state: State<'_, ChatState>,
    id: String,
    title: String,
) -> Result<SummaryDto, String> {
    off_main(&state, "chat_rename", move |s| s.rename(&id, &title)).await
}

#[tauri::command]
pub async fn chat_delete(state: State<'_, ChatState>, id: String) -> Result<bool, String> {
    off_main(&state, "chat_delete", move |s| s.delete(&id)).await
}

#[tauri::command]
pub async fn chat_send(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
    content: String,
    model: String,
    attachments: Option<Vec<String>>,
    on_event: Channel<Value>,
) -> Result<Value, String> {
    off_main(&state, "chat_send", move |s| {
        let files = attachments.unwrap_or_default();
        s.send_with_files(chat_id.as_deref(), &content, &model, &files, sink(on_event))
    })
    .await
}

#[tauri::command]
pub async fn chat_edit(
    state: State<'_, ChatState>,
    chat_id: String,
    message_id: String,
    content: String,
    model: String,
    on_event: Channel<Value>,
) -> Result<Value, String> {
    off_main(&state, "chat_edit", move |s| {
        s.edit(&chat_id, &message_id, &content, &model, sink(on_event))
    })
    .await
}

#[tauri::command]
pub async fn chat_regenerate(
    state: State<'_, ChatState>,
    chat_id: String,
    model: String,
    on_event: Channel<Value>,
) -> Result<Value, String> {
    off_main(&state, "chat_regenerate", move |s| {
        s.regenerate(&chat_id, &model, sink(on_event))
    })
    .await
}

#[tauri::command]
pub async fn chat_stop(state: State<'_, ChatState>, chat_id: String) -> Result<bool, String> {
    off_main(&state, "chat_stop", move |s| Ok(s.stop(&chat_id))).await
}

// ---- Observatory's own: pin, export, delete all, request bodies, ask before each lookup ----

#[tauri::command]
pub async fn chat_pin(
    state: State<'_, ChatState>,
    id: String,
    pinned: bool,
) -> Result<SummaryDto, String> {
    off_main(&state, "chat_pin", move |s| s.pin(&id, pinned)).await
}

#[tauri::command]
pub async fn chat_export(
    state: State<'_, ChatState>,
    id: String,
    format: String,
    text: Option<String>,
) -> Result<Value, String> {
    off_main(&state, "chat_export", move |s| {
        s.export(&id, &format, text.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn chats_delete_all(
    state: State<'_, ChatState>,
    confirm: String,
) -> Result<Value, String> {
    off_main(&state, "chats_delete_all", move |s| s.delete_all(&confirm)).await
}

#[tauri::command]
pub async fn chat_request_body(
    state: State<'_, ChatState>,
    chat_id: String,
    message_id: String,
) -> Result<Value, String> {
    off_main(&state, "chat_request_body", move |s| {
        s.request_body(&chat_id, &message_id)
    })
    .await
}

#[tauri::command]
pub async fn chat_lookup_answer(
    state: State<'_, ChatState>,
    chat_id: String,
    lookup_id: String,
    allow: bool,
) -> Result<bool, String> {
    off_main(&state, "chat_lookup_answer", move |s| {
        s.answer_lookup(&chat_id, &lookup_id, allow)
    })
    .await
}
