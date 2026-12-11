use super::{discover, service::ModelLibrary};
use crate::{applog, bridge_util::off_main};
use serde_json::Value;
use std::sync::Arc;
use tauri::State;
use tauri::ipc::Channel;

const TASK: &str = "The model library task failed";

#[tauri::command]
pub async fn models_installed(state: State<'_, Arc<ModelLibrary>>) -> Result<Value, String> {
    off_main(Arc::clone(&state), "models_installed", TASK, |s| {
        s.installed()
    })
    .await
}

#[tauri::command]
pub async fn models_delete(
    state: State<'_, Arc<ModelLibrary>>,
    name: String,
) -> Result<(), String> {
    off_main(Arc::clone(&state), "models_delete", TASK, move |s| {
        s.delete(&name)
    })
    .await
}

#[tauri::command]
pub async fn models_test(
    state: State<'_, Arc<ModelLibrary>>,
    name: String,
    on_started: Channel<bool>,
) -> Result<Value, String> {
    off_main(Arc::clone(&state), "models_test", TASK, move |s| {
        s.test(&name, || {
            let _ = on_started.send(true);
        })
    })
    .await
}

#[tauri::command]
pub async fn models_test_cancel(state: State<'_, Arc<ModelLibrary>>) -> Result<bool, String> {
    off_main(Arc::clone(&state), "models_test_cancel", TASK, |s| {
        Ok(s.cancel_test())
    })
    .await
}

#[tauri::command]
pub async fn models_discover(
    query: String,
    mode: State<'_, crate::telemetry::bridge::SelfTest>,
) -> Result<discover::Search, String> {
    if mode.out.is_some() {
        return Err("Online model searches are unavailable during the app self-test.".into());
    }
    let result = match discover::SEARCHES.start() {
        Ok(_flight) => discover::search(&query).await,
        Err(busy) => Err(busy),
    };
    applog::logged("models_discover", result)
}
