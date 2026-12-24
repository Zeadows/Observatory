//! Declares the app's own commands so each must be granted explicitly in
//! `capabilities/default.json` (Tauri denies any command not granted there), and stages the
//! page for embedding (see `stage_ui`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

const COMMANDS: &[&str] = &[
    // S1b: start-up faults, asked first by the page
    "startup_status",
    "telemetry_snapshot",
    "telemetry_history",
    "selftest_report",
    "selftest_mode",
    "app_info",
    "log_ui_error",
    "diag_export",
    "chat_models",
    "chats_list",
    "chat_get",
    "chat_create",
    "chat_rename",
    "chat_delete",
    "chat_send",
    "chat_edit",
    "chat_regenerate",
    "chat_stop",
    // S6a: show another version of a message (edit and regenerate keep the old one)
    "chat_version_switch",
    "chat_branches",
    "chat_branch_show",
    "chat_branch_files",
    "chat_replay",
    // Review step 1: what an existing chat sends to a newly chosen computer
    "chat_history_choice",
    // Pin, export, delete all, "Copy request (JSON)", "Ask before each lookup"
    "chat_pin",
    "chat_knowledge_set",
    "chat_knowledge_used",
    "knowledge_list",
    "knowledge_get",
    "knowledge_embedding",
    "knowledge_create",
    "knowledge_rename",
    "knowledge_delete",
    "knowledge_delete_all",
    "knowledge_add",
    "knowledge_remove_source",
    "knowledge_index",
    "knowledge_check",
    "knowledge_cancel",
    "knowledge_pdf_bytes",
    "knowledge_pdf_text",
    "workflow_catalogue",
    "workflow_list",
    "workflow_get",
    "workflow_create",
    "workflow_save",
    "workflow_rename",
    "workflow_duplicate",
    "workflow_delete",
    "workflow_delete_all",
    "workflow_import",
    "workflow_export",
    "workflow_pick",
    "workflow_review",
    "workflow_run",
    "workflow_stop",
    "workflow_status",
    "workflow_answer",
    "workflow_record",
    "memory_list",
    "memory_save",
    "memory_pin",
    "memory_delete",
    "memory_forget",
    "memory_export",
    "memory_import",
    "memory_targets",
    "chat_export",
    "chats_delete_all",
    "chat_request_body",
    "chat_lookup_answer",
    // S5: the pre-send estimate, manual summaries, the event log
    "chat_estimate",
    "chat_summarise",
    "chat_compact_now",
    "chat_summary_save",
    "chat_summary_remove",
    "diag_events",
    // S1a: damaged chat files listed and moved aside (Settings › Data)
    "chats_damaged",
    "chat_move_aside",
    "settings_get",
    "settings_save",
    "remote_ollama_save",
    "compatible_server_save",
    "settings_save_model",
    "models_details",
    "models_loaded",
    "models_unload",
    // S13: the model library, local tests, and explicit public catalog search.
    "models_installed",
    "models_fit_save",
    "models_delete",
    "models_test",
    "models_test_cancel",
    "models_discover",
    "open_external",
    // S12b: app profiles, and theme and profile files (the dialogs open from Rust)
    "appearance_profiles",
    "appearance_profile_preview",
    "appearance_profile_apply",
    "appearance_export",
    "appearance_import",
    "upload_add",
    "upload_text",
    "upload_image",
    "upload_delete",
    "side_chat_destination",
    "side_chat_send",
    "side_chat_stop",
    "preview_create",
    "usage_get",
    "open_folder",
    // S3: import cancel, backup, restore and the trash (folders are picked in Rust)
    "backup_status",
    "backup_create",
    "restore_check",
    "restore_stage",
    "restore_cancel",
    "trash_list",
    "trash_restore",
    "trash_delete",
    "trash_restore_all",
    "trash_empty",
    // M3: Undo records and workspace search vectors (sizes, cleanup with a native confirmation)
    "recovery_get",
    "recovery_clean_checkpoints",
    "recovery_clean_vectors",
    // The caches of commands (Linux)
    "command_caches_clear",
    // 2d-3/4: skills and Developer mode
    "skills_list",
    "skills_audit",
    "skills_switch",
    "skills_save",
    "skills_delete",
    "skills_core",
    "dev_folder_add",
    "dev_folder_remove",
    "dev_browse",
    "dev_attach",
    "dev_pdf_bytes",
    // S2b: the permission engine (profiles, saved rules, "Ask before each lookup")
    "mcp_get",
    "mcp_pick",
    "mcp_save",
    "mcp_action",
    "mcp_set_tool",
    "mcp_tool_definition",
    "mcp_set_chat",
    "permissions_get",
    "permission_set_profile",
    "permission_set_ask",
    // H2: how file changes are approved, and undoing a reply's changes
    "permission_set_edit_approval",
    "permission_command_rules",
    "permission_set_mode",
    "permission_revoke_test_trust",
    "chat_set_effort",
    "chat_undo",
    "permission_rule_remove",
    "permission_rules_reset",
    // S8a: the Local AI control, the setup's system check and model downloads
    "local_ai_status",
    "local_ai_start",
    "local_ai_stop",
    "setup_check",
    "models_pull",
    "models_pull_cancel",
    // S8b: the one-click Ollama install and "Allow an unsigned Ollama" (native confirmation)
    "ollama_install",
    "ollama_install_cancel",
    "local_ai_allow_unsigned",
    // S8b: updates, through our own commands only (no updater plugin permission is granted)
    "updates_status",
    "updates_check",
    "updates_download",
    "updates_cancel",
    "updates_install",
    // S10: the pop-out Monitor window (the window itself gets only status and on-top, through
    // capabilities/monitor-window.json)
    "monitor_window_open",
    "monitor_window_status",
    "monitor_window_set_on_top",
    "monitor_window_reset",
    // Polish C: unsaved text holds a close of the main window.
    "close_guard_set",
    "close_guard_close",
    // S18a: the tray and Quit, and quick ask's settings.
    "tray_status",
    "tray_set",
    "tray_first_close",
    "app_quit",
    "quick_ask_settings",
    "quick_ask_set",
    "quick_ask_shortcut",
    "quick_ask_open",
    // S18a: for the quick ask box only, through capabilities/quick-ask.json. The main window is
    // not granted these.
    "quick_ask_state",
    "quick_ask_send",
    "quick_ask_stop",
    "quick_ask_hide",
    "quick_ask_fit",
    "quick_ask_open_chat",
];

/// Copies the page (`app/ui`) into `gen/ui`, leaving out `app/ui/tests`, so the tests and their
/// fixtures are not embedded in the app. `tauri.conf.json`'s `frontendDist` points at `gen/ui`.
/// A plain copy, not a bundler: the files are embedded exactly as written. A file is rewritten
/// only when its content differs, and then gets the current time, so whatever lands in gen/ui
/// is always newer than the last embed and is picked up. Unchanged files are not touched, so
/// repeat builds settle (one extra run of this script after index.html changes, then none).
/// Cargo decides whether to run this script at all from pp/ui's modification times, so a
/// file put back with an older time (not what git does) needs a touch or cargo clean.
fn stage_ui() {
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let source = manifest_dir.join("../ui");
    let staged = manifest_dir.join("gen/ui");
    // A directory here is scanned recursively by Cargo (including tests/, which used to be
    // embedded and tracked anyway). The staged index.html is listed so that a deleted `gen/ui`
    // is staged again.
    println!("cargo:rerun-if-changed={}", source.display());
    println!(
        "cargo:rerun-if-changed={}",
        staged.join("index.html").display()
    );
    sync_dir(&source, &staged, &["tests"])
        .unwrap_or_else(|error| panic!("failed to copy app/ui into gen/ui: {error}"));
}

/// Makes `to` hold exactly what `from` holds, minus the top-level names in `skip`.
fn sync_dir(from: &Path, to: &Path, skip: &[&str]) -> io::Result<()> {
    fs::create_dir_all(to)?;
    let mut kept = HashSet::new();
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if skip.iter().any(|s| name == *s) {
            continue;
        }
        let source = entry.path();
        let target = to.join(&name);
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            return Err(io::Error::other(format!(
                "{} is a link; app/ui must hold only plain files and folders",
                source.display()
            )));
        }
        if file_type.is_dir() {
            if target.is_file() {
                fs::remove_file(&target)?;
            }
            sync_dir(&source, &target, &[])?;
        } else {
            if target.is_dir() {
                fs::remove_dir_all(&target)?;
            }
            let bytes = fs::read(&source)?;
            if fs::read(&target).ok().as_deref() != Some(bytes.as_slice()) {
                // A plain write stamps the file with the current time. The source's time must not be
                // copied: a restored older file would then look unchanged to the embedding step and
                // the previous page would stay in the app.
                fs::write(&target, &bytes)?;
            }
        }
        kept.insert(name);
    }
    for entry in fs::read_dir(to)? {
        let entry = entry?;
        if kept.contains(&entry.file_name()) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

fn main() {
    stage_ui();
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
