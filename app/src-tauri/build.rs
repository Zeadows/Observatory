//! Declares the app's own commands so each must be granted explicitly in
//! `capabilities/default.json` (Tauri denies any command not granted there).

const COMMANDS: &[&str] = &[
    "telemetry_snapshot",
    "telemetry_history",
    "selftest_report",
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
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
