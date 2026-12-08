//! Settings > Usage and Settings > Data (import from LOCAL): thin Tauri commands over
//! [`UsageService`] and [`ImportService`]. Everything runs off the main thread (folders are
//! walked and files read). Errors are logged by command name, never with content.

use crate::applog;
use crate::import_service::{ImportService, Winner};
use crate::usage_service::UsageService;
use serde_json::Value;
use std::sync::Arc;
use tauri::State;

/// Managed state: the usage and import services.
pub struct DataState {
    usage: Arc<UsageService>,
    import: Arc<ImportService>,
}

impl DataState {
    pub fn new(usage: UsageService, import: ImportService) -> Self {
        Self {
            usage: Arc::new(usage),
            import: Arc::new(import),
        }
    }
}

async fn blocking<T: Send + 'static>(
    command: &'static str,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let result = tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("The task failed: {e}"))
        .and_then(|r| r);
    applog::logged(command, result)
}

/// Disk space and per-model totals (kept for a minute unless `fresh`). `modelsDir`: the
/// owner's models folder, `null` for Ollama's default.
#[tauri::command]
pub async fn usage_get(
    state: State<'_, DataState>,
    fresh: bool,
    models_dir: Option<String>,
) -> Result<Value, String> {
    let usage = Arc::clone(&state.usage);
    blocking("usage_get", move || {
        usage.usage(fresh, models_dir.as_deref())
    })
    .await
}

/// `{ path, exists }` for LOCAL's default data folder. Nothing inside it is read.
#[tauri::command]
pub async fn import_default_path(state: State<'_, DataState>) -> Result<Value, String> {
    let import = Arc::clone(&state.import);
    blocking("import_default_path", move || Ok(import.default_path())).await
}

/// A dry run of the import from `path`: what would happen to each file and setting.
#[tauri::command]
pub async fn import_preview(
    state: State<'_, DataState>,
    path: String,
    winner: String,
) -> Result<Value, String> {
    let import = Arc::clone(&state.import);
    blocking("import_preview", move || {
        import.preview(&path, Winner::parse(&winner)?)
    })
    .await
}

/// Imports from `path`; returns the same report as the dry run, for what was done.
#[tauri::command]
pub async fn import_run(
    state: State<'_, DataState>,
    path: String,
    winner: String,
) -> Result<Value, String> {
    let import = Arc::clone(&state.import);
    blocking("import_run", move || {
        import.run(&path, Winner::parse(&winner)?)
    })
    .await
}

/// Shows one of Observatory's own folders (or the measured models folder) in Explorer. Any
/// other path is refused; see `folders.rs`.
#[tauri::command]
pub async fn open_folder(state: State<'_, DataState>, path: String) -> Result<(), String> {
    let usage = Arc::clone(&state.usage);
    blocking("open_folder", move || {
        crate::folders::open_folder(&path, &usage.open_roots())
    })
    .await
}
