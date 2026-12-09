//! Declares the app's own commands so each must be granted explicitly in
//! `capabilities/default.json` (Tauri denies any command not granted there).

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
    // Pin, export, delete all, "Copy request (JSON)", "Ask before each lookup"
    "chat_pin",
    "chat_export",
    "chats_delete_all",
    "chat_request_body",
    "chat_lookup_answer",
    // S1a: damaged chat files listed and moved aside (Settings › Data)
    "chats_damaged",
    "chat_move_aside",
    "settings_get",
    "settings_save",
    "settings_save_model",
    "models_details",
    "models_loaded",
    "models_unload",
    "open_external",
    "upload_add",
    "upload_text",
    "upload_image",
    "upload_delete",
    "side_chat_send",
    "side_chat_stop",
    "preview_create",
    "usage_get",
    "import_default_path",
    "import_preview",
    "import_run",
    "open_folder",
    // S3: import cancel, backup, restore and the trash (folders are picked in Rust)
    "import_cancel",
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
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
