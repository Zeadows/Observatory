//! The side chat's Tauri commands: thin wrappers over [`SideChatService`]. Events reach the
//! page through the `onEvent` channel, as `chat_send`'s do.

use crate::applog::{self, Logger};
use crate::side_chat::{SideChatService, Sink};
use observatory_chats::SettingsStore;
use observatory_ollama::{OllamaClient, StreamConfig};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use tauri::State;
use tauri::ipc::Channel;

/// Managed state: the one side chat of the app.
pub struct SideChatState(Arc<SideChatService>);

impl SideChatState {
    pub fn open(
        data_dir: &Path,
        settings: Arc<SettingsStore>,
        client: OllamaClient,
        log: Arc<Logger>,
    ) -> Result<Self, String> {
        let service = SideChatService::new(data_dir, settings, client, StreamConfig::default())?
            .with_logger(log);
        Ok(Self(Arc::new(service)))
    }

    /// The service (Settings > Usage reads its in-memory counts).
    pub fn service(&self) -> Arc<SideChatService> {
        Arc::clone(&self.0)
    }
}

fn sink(channel: Channel<Value>) -> Sink {
    Box::new(move |event| {
        let _ = channel.send(event);
    })
}

/// Asks a side question. `messages` is the whole side conversation (`[{ role, content }]`,
/// the last one the question); `mainChatId` adds a read-only copy of that chat as background.
/// Resolves with the `start` event once the reply has started.
#[tauri::command]
pub async fn side_chat_send(
    state: State<'_, SideChatState>,
    messages: Value,
    main_chat_id: Option<String>,
    on_event: Channel<Value>,
) -> Result<Value, String> {
    let service = Arc::clone(&state.0);
    let result = tauri::async_runtime::spawn_blocking(move || {
        service.send(&messages, main_chat_id.as_deref(), sink(on_event))
    })
    .await
    .map_err(|e| format!("The side chat task failed: {e}"))
    .and_then(|r| r);
    applog::logged("side_chat_send", result)
}

/// Stops the side reply; `true` if one was running.
#[tauri::command]
pub fn side_chat_stop(state: State<'_, SideChatState>) -> bool {
    state.0.stop()
}
