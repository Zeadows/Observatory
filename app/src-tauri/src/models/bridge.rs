use super::{discover, service::ModelLibrary};
use crate::{applog, bridge_util::off_main};
use serde_json::Value;
use std::sync::Arc;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, Runtime, State};

const TASK: &str = "The model library task failed";
const UNAVAILABLE: &str = "The model library is unavailable because the app data folder could not be opened. Restart Observatory; the log file has the details.";

/// The model library, or a plain error when the app started without its data folder (then it
/// was never set up, and asking Tauri for it directly would fail inside the command).
pub(crate) fn library<R: Runtime>(app: &AppHandle<R>) -> Result<Arc<ModelLibrary>, String> {
    app.try_state::<Arc<ModelLibrary>>()
        .map(|state| Arc::clone(&state))
        .ok_or_else(|| UNAVAILABLE.to_owned())
}

#[tauri::command]
pub async fn models_installed(app: AppHandle) -> Result<Value, String> {
    let library = applog::logged("models_installed", library(&app))?;
    off_main(library, "models_installed", TASK, |s| s.installed()).await
}

#[tauri::command]
pub async fn models_fit_save(app: AppHandle, change: super::fit::Change) -> Result<Value, String> {
    let library = applog::logged("models_fit_save", library(&app))?;
    off_main(library, "models_fit_save", TASK, move |s| {
        s.save_fit(change)
    })
    .await
}

#[tauri::command]
pub async fn models_delete(app: AppHandle, name: String) -> Result<(), String> {
    let library = applog::logged("models_delete", library(&app))?;
    off_main(library, "models_delete", TASK, move |s| s.delete(&name)).await
}

#[tauri::command]
pub async fn models_test(
    app: AppHandle,
    name: String,
    context: Option<u64>,
    on_started: Channel<bool>,
) -> Result<Value, String> {
    let library = applog::logged("models_test", library(&app))?;
    off_main(library, "models_test", TASK, move |s| {
        s.test(&name, context, || {
            let _ = on_started.send(true);
        })
    })
    .await
}

#[tauri::command]
pub async fn models_test_cancel(app: AppHandle) -> Result<bool, String> {
    let library = applog::logged("models_test_cancel", library(&app))?;
    off_main(library, "models_test_cancel", TASK, |s| Ok(s.cancel_test())).await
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

#[cfg(test)]
mod tests {
    use super::*;
    use observatory_ollama::OllamaClient;

    #[test]
    fn without_the_data_folder_the_commands_get_a_plain_error() {
        let app = tauri::test::mock_app();
        let missing = library(app.handle()).err().unwrap();
        assert!(missing.contains("app data folder"), "{missing}");

        let client = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
        app.manage(Arc::new(ModelLibrary::new(
            client,
            std::env::temp_dir().join("unused-model-tests.json"),
        )));
        assert!(library(app.handle()).is_ok());
    }
}
