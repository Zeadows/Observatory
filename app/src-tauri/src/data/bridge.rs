//! Settings > Usage and Settings > Data (import from LOCAL; S3: backup, restore, trash): thin
//! Tauri commands over [`UsageService`], [`ImportService`] and [`Safety`]. Everything runs off
//! the main thread (folders are walked, files read, and the folder dialog blocks). Errors are
//! logged by command name, never with content. No command takes a path for a backup, a
//! restore or an export: Rust asks the folder picker.

use crate::bridge_util::blocking;
use crate::data::import::{ImportService, Winner};
use crate::data::picker::{FolderPicker, Purpose, title_for};
use crate::data::safety::Safety;
use crate::data::usage::UsageService;
use serde_json::{Value, json};
use std::sync::Arc;
use tauri::State;
use tauri::ipc::Channel;

/// Managed state: the usage and import services.
pub struct DataState {
    usage: Arc<UsageService>,
    import: Arc<ImportService>,
    safety: Arc<Safety>,
    picker: Arc<dyn FolderPicker>,
}

impl DataState {
    pub fn new(
        usage: UsageService,
        import: ImportService,
        safety: Arc<Safety>,
        picker: Arc<dyn FolderPicker>,
    ) -> Self {
        Self {
            usage: Arc::new(usage),
            import: Arc::new(import),
            safety,
            picker,
        }
    }
}

const TASK: &str = "The task failed";

/// Disk space and per-model totals (kept for a minute unless `fresh`). The models folder is
/// the one saved in the settings (`modelsFolder`), or Ollama's default.
#[tauri::command]
pub async fn usage_get(state: State<'_, DataState>, fresh: bool) -> Result<Value, String> {
    let usage = Arc::clone(&state.usage);
    blocking("usage_get", TASK, move || usage.usage_saved(fresh)).await
}

/// The folder chosen in the native dialog, or None if cancelled.
#[tauri::command]
pub async fn import_pick_folder(state: State<'_, DataState>) -> Result<Option<String>, String> {
    let picker = Arc::clone(&state.picker);
    blocking("import_pick_folder", TASK, move || {
        let purpose = Purpose::ImportLocal;
        picker
            .pick(purpose, title_for(purpose), None)
            .map(|path| {
                path.into_os_string()
                    .into_string()
                    .map_err(|_| "That folder path must be valid Unicode".to_owned())
            })
            .transpose()
    })
    .await
}

/// A dry run of the import from `path`: what would happen to each file and setting.
#[tauri::command]
pub async fn import_preview(
    state: State<'_, DataState>,
    path: String,
    winner: String,
) -> Result<Value, String> {
    let import = Arc::clone(&state.import);
    blocking("import_preview", TASK, move || {
        import.preview(&path, Winner::parse(&winner)?)
    })
    .await
}

/// Imports from `path`; returns the same report as the dry run, for what was done. Through
/// `onEvent` progress events (`{ type: "progress", phase, done, total }`) arrive meanwhile.
#[tauri::command]
pub async fn import_run(
    state: State<'_, DataState>,
    path: String,
    winner: String,
    on_event: Channel<Value>,
) -> Result<Value, String> {
    let import = Arc::clone(&state.import);
    blocking("import_run", TASK, move || {
        let winner = Winner::parse(&winner)?;
        import.run_with(&path, winner, &mut |event| {
            let _ = on_event.send(event);
        })
    })
    .await
}

/// Asks a running import to stop after the chat it is on. `false` when none is running.
#[tauri::command]
pub async fn import_cancel(state: State<'_, DataState>) -> Result<bool, String> {
    let import = Arc::clone(&state.import);
    blocking("import_cancel", TASK, move || Ok(import.cancel())).await
}

// ---- S3: backup, restore and the trash -------------------------------------------------------

macro_rules! safety_command {
    ($name:ident, $text:literal, |$s:ident $(, $arg:ident : $ty:ty)*| $body:expr) => {
        #[tauri::command]
        pub async fn $name(state: State<'_, DataState> $(, $arg: $ty)*) -> Result<Value, String> {
            let $s = Arc::clone(&state.safety);
            blocking($text, TASK, move || $body).await
        }
    };
}

// The automatic backups folder, a staged restore, the trash's retention.
safety_command!(backup_status, "backup_status", |s| Ok(s.status()));
// "Back up now…": opens the folder dialog in Rust, then writes and verifies the backup.
safety_command!(backup_create, "backup_create", |s| s.backup_now());
// "Restore from backup…": opens the folder dialog, checks the backup, reports (writes nothing).
safety_command!(restore_check, "restore_check", |s| s.restore_check());
// Stages the backup the last check passed, applied at the next start. `manifest` is the
// check report's `manifestSha256`: the backup must still be exactly what the owner saw.
safety_command!(restore_stage, "restore_stage", |s, manifest: String| s
    .restore_stage(&manifest));
safety_command!(restore_cancel, "restore_cancel", |s| s
    .restore_cancel()
    .map(|had| json!({ "cancelled": had })));
safety_command!(trash_list, "trash_list", |s| Ok(s.trash_list()));
safety_command!(trash_restore, "trash_restore", |s, id: String| s
    .trash_restore(&id));
safety_command!(trash_delete, "trash_delete", |s, id: String| s
    .trash_delete(&id)
    .map(|ok| json!({ "deleted": ok })));
safety_command!(trash_restore_all, "trash_restore_all", |s| Ok(
    s.trash_restore_all()
));
safety_command!(trash_empty, "trash_empty", |s, confirm: String| s
    .trash_empty(&confirm));

/// Shows one of Observatory's own folders (or the measured models folder) in Explorer. Any
/// other path is refused; see `data/folders.rs`.
#[tauri::command]
pub async fn open_folder(state: State<'_, DataState>, path: String) -> Result<(), String> {
    let usage = Arc::clone(&state.usage);
    blocking("open_folder", TASK, move || {
        crate::data::folders::open_folder(&path, &usage.open_roots())
    })
    .await
}
