//! Declares the app's own commands so each must be granted explicitly in
//! `capabilities/default.json` (Tauri denies any command not granted there).

const COMMANDS: &[&str] = &[
    "telemetry_snapshot",
    "telemetry_history",
    "selftest_report",
    "selftest_mode",
    "app_info",
    "log_ui_error",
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
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
