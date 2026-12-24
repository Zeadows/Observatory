//! Settings > Usage and Settings > Data (S3: backup, restore, trash): thin Tauri commands
//! over [`UsageService`] and [`Safety`]. Everything runs off
//! the main thread (folders are walked, files read, and the folder dialog blocks). Errors are
//! logged by command name, never with content. No command takes a path for a backup, a
//! restore or an export: Rust asks the folder picker.

use crate::bridge_util::blocking;
use crate::data::recovery::Recovery;
use crate::data::safety::Safety;
use crate::data::usage::UsageService;
use serde_json::{Value, json};
use std::sync::Arc;
use tauri::State;

/// Managed state: the usage and safety services, and (M3) the Undo records and search vectors.
pub struct DataState {
    usage: Arc<UsageService>,
    safety: Arc<Safety>,
    recovery: Option<Arc<Recovery>>,
}

impl DataState {
    pub fn new(usage: UsageService, safety: Arc<Safety>) -> Self {
        Self {
            usage: Arc::new(usage),
            safety,
            recovery: None,
        }
    }

    /// M3: Settings › Data › "Undo records and search vectors".
    pub fn with_recovery(mut self, recovery: Recovery) -> Self {
        self.recovery = Some(Arc::new(recovery));
        self
    }

    fn recovery(&self) -> Result<Arc<Recovery>, String> {
        self.recovery
            .clone()
            .ok_or_else(|| "Undo records can't be read right now.".to_owned())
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

// ---- M3: Undo records and workspace search vectors ----------------------------------------------

/// Their sizes per workspace folder, and that backups leave them out.
#[tauri::command]
pub async fn recovery_get(state: State<'_, DataState>) -> Result<Value, String> {
    let recovery = state.recovery()?;
    blocking("recovery_get", TASK, move || Ok(recovery.inventory())).await
}

/// Deletes one folder's Undo records after a native confirmation (`folder` as listed; `""` for
/// records whose folder is not known).
#[tauri::command]
pub async fn recovery_clean_checkpoints(
    state: State<'_, DataState>,
    folder: String,
) -> Result<Value, String> {
    let recovery = state.recovery()?;
    blocking("recovery_clean_checkpoints", TASK, move || {
        recovery.clean_checkpoints(&folder)
    })
    .await
}

/// Deletes one folder's search vectors after a native confirmation (`id` as listed).
#[tauri::command]
pub async fn recovery_clean_vectors(
    state: State<'_, DataState>,
    id: String,
) -> Result<Value, String> {
    let recovery = state.recovery()?;
    blocking("recovery_clean_vectors", TASK, move || {
        recovery.clean_vectors(&id)
    })
    .await
}

/// Deletes the caches commands left (Linux), or leaves that for when the running command ends.
/// Tools fill them again, so nothing is asked first.
#[tauri::command]
pub async fn command_caches_clear() -> Result<Value, String> {
    blocking("command_caches_clear", TASK, || {
        crate::dev::commands::sandbox::clear_caches().map(|now| json!({ "cleared": now }))
    })
    .await
}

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
