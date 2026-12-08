//! Observatory desktop app: a Tauri 2 shell over `observatory-core`.
//!
//! The Rust side owns every privileged operation (native telemetry, chat and settings storage,
//! Ollama, and opening checked web links in the default browser).
//! The webview gets data only through the commands registered below, the `telemetry` event and
//! the chat commands' event channels, all limited by `capabilities/default.json`. No shell,
//! filesystem or HTTP plugin is enabled.
//!
//! Self-test mode (`OBSERVATORY_SELFTEST_OUT=<file>`): the window stays hidden; once the page
//! has rendered live samples it reports back, the app measures the memory of its whole process
//! tree (including WebView2), writes a JSON report to the file and exits. Used for headless
//! verification and resource measurement without opening a window on the desktop.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chat_bridge;
mod chat_service;
mod external;
mod settings_bridge;
mod settings_service;
mod telemetry_bridge;
#[cfg(test)]
mod test_support;
mod upload_bridge;
mod upload_service;

use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::Manager;

/// How long self-test waits for the page before giving up (idle measurement time is added).
const SELFTEST_TIMEOUT: Duration = Duration::from_secs(30);

fn main() {
    let selftest_out = std::env::var_os("OBSERVATORY_SELFTEST_OUT");
    let started = Instant::now();

    let result = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            telemetry_bridge::telemetry_snapshot,
            telemetry_bridge::telemetry_history,
            telemetry_bridge::selftest_report,
            chat_bridge::chat_models,
            chat_bridge::chats_list,
            chat_bridge::chat_get,
            chat_bridge::chat_create,
            chat_bridge::chat_rename,
            chat_bridge::chat_delete,
            chat_bridge::chat_send,
            chat_bridge::chat_edit,
            chat_bridge::chat_regenerate,
            chat_bridge::chat_stop,
            settings_bridge::settings_get,
            settings_bridge::settings_save,
            settings_bridge::settings_save_model,
            settings_bridge::models_details,
            settings_bridge::models_loaded,
            settings_bridge::models_unload,
            settings_bridge::open_external,
            upload_bridge::upload_add,
            upload_bridge::upload_text,
            upload_bridge::upload_image,
            upload_bridge::upload_delete,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let bridge = telemetry_bridge::TelemetryBridge::start(handle.clone())?;
            app.manage(bridge);
            // Chats and settings live in Observatory's own data folder, never in LOCAL's.
            let data_dir = app.path().app_data_dir()?;
            let settings = Arc::new(observatory_chats::SettingsStore::open(&data_dir)?);
            app.manage(chat_bridge::ChatState::open(
                &data_dir,
                Arc::clone(&settings),
            )?);
            app.manage(settings_bridge::SettingsState::new(settings));
            app.manage(telemetry_bridge::SelfTest {
                out: selftest_out.clone().map(Into::into),
                started,
                idle_secs: std::env::var("OBSERVATORY_SELFTEST_IDLE_SECS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0),
            });
            match &selftest_out {
                None => {
                    if let Some(window) = app.get_webview_window("main") {
                        window.show()?;
                    }
                }
                Some(_) => {
                    let idle = app.state::<telemetry_bridge::SelfTest>().idle_secs;
                    std::thread::spawn(move || {
                        std::thread::sleep(SELFTEST_TIMEOUT + Duration::from_secs(idle));
                        eprintln!("self-test timed out: the page never reported");
                        handle.exit(2);
                    });
                }
            }
            Ok(())
        })
        .run(tauri::generate_context!());

    if let Err(error) = result {
        eprintln!("Observatory failed to start: {error}");
        std::process::exit(1);
    }
}
