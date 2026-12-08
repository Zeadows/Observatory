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
//!
//! Chat self-test (`OBSERVATORY_SELFTEST_CHAT=1` as well): the page also sends a chat and opens
//! Settings, against a fake Ollama and a temporary data folder (see `selftest.rs`).
//!
//! A local log (`<data dir>/logs/observatory.log`, see `applog.rs`) records start-up,
//! shutdown, errors, chat turn timings and panics, never any message text.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod applog;
mod chat_bridge;
mod chat_service;
mod data_bridge;
mod dev_policy;
mod dev_service;
mod dev_tools;
mod diag_bridge;
mod external;
mod fake_ollama;
mod folders;
mod import_service;
mod preview_bridge;
mod preview_check;
mod preview_service;
mod request_body;
mod request_record;
#[cfg(test)]
mod security_tests;
mod selftest;
mod selftest_preview;
mod settings_bridge;
mod settings_service;
mod side_chat;
mod side_chat_bridge;
mod skills_bridge;
mod skills_service;
mod skills_session;
mod skills_store;
mod telemetry_bridge;
#[cfg(test)]
mod test_support;
mod tool_permissions;
mod upload_bridge;
mod upload_service;
mod usage_service;
mod win_fs;

use observatory_ollama::OllamaClient;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{Manager, RunEvent};

/// How long self-test waits for the page before giving up (idle measurement time is added).
const SELFTEST_TIMEOUT: Duration = Duration::from_secs(30);

fn main() {
    let selftest_out = std::env::var_os("OBSERVATORY_SELFTEST_OUT");
    // The chat self-test only exists together with the self-test output file.
    let chat_selftest = if selftest_out.is_some()
        && std::env::var("OBSERVATORY_SELFTEST_CHAT").is_ok_and(|v| v == "1")
    {
        match selftest::ChatSelfTest::start() {
            Ok(chat) => Some(Arc::new(chat)),
            Err(error) => {
                eprintln!("Could not prepare the chat self-test: {error}");
                std::process::exit(1);
            }
        }
    } else {
        None
    };
    let started = Instant::now();

    let mut context = tauri::generate_context!();
    if let Some(chat) = &chat_selftest {
        // The page's own storage (cached theme, last tab) goes to the temporary folder too.
        for window in &mut context.config_mut().app.windows {
            window.data_directory = Some(chat.webview_dir());
        }
    }
    // The plain self-test keeps the app's real chats and settings (it never writes them), but
    // its log goes to a temporary folder too, so a test run leaves nothing in the owner's log.
    let log_scratch =
        (selftest_out.is_some() && chat_selftest.is_none()).then(selftest::scratch_root);
    let cleanup_root: Option<PathBuf> = chat_selftest
        .as_ref()
        .map(|c| c.root.clone())
        .or_else(|| log_scratch.clone());
    let setup_chat = chat_selftest.clone();

    let built = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            telemetry_bridge::telemetry_snapshot,
            telemetry_bridge::telemetry_history,
            telemetry_bridge::selftest_report,
            telemetry_bridge::selftest_mode,
            diag_bridge::app_info,
            diag_bridge::log_ui_error,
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
            chat_bridge::chat_pin,
            chat_bridge::chat_export,
            chat_bridge::chats_delete_all,
            chat_bridge::chat_request_body,
            chat_bridge::chat_lookup_answer,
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
            // 2d-5: side chat, HTML preview, Usage, import from LOCAL.
            side_chat_bridge::side_chat_send,
            side_chat_bridge::side_chat_stop,
            preview_bridge::preview_create,
            data_bridge::usage_get,
            data_bridge::import_default_path,
            data_bridge::import_preview,
            data_bridge::import_run,
            data_bridge::open_folder,
            skills_bridge::skills_list,
            skills_bridge::skills_audit,
            skills_bridge::skills_switch,
            skills_bridge::skills_save,
            skills_bridge::skills_delete,
            skills_bridge::skills_core,
            skills_bridge::dev_folder_add,
            skills_bridge::dev_folder_remove,
            skills_bridge::dev_browse,
            skills_bridge::dev_attach,
            skills_bridge::dev_pdf_bytes,
        ])
        .register_uri_scheme_protocol(preview_bridge::scheme(), preview_bridge::protocol)
        .setup(move |app| {
            let handle = app.handle().clone();
            // Chats, settings and the log live in Observatory's own data folder, never in
            // LOCAL's. The chat self-test uses a temporary folder and its own fake Ollama.
            let data_dir = match &setup_chat {
                Some(chat) => chat.data_dir.clone(),
                None => app.path().app_data_dir()?,
            };
            let log_base = log_scratch.clone().unwrap_or_else(|| data_dir.clone());
            let logger = applog::Logger::open(&log_base)?;
            applog::install(&logger);
            applog::install_panic_hook(&logger);
            logger.info(&format!(
                "startup: Observatory {} (data dir {}){}",
                env!("CARGO_PKG_VERSION"),
                data_dir.display(),
                if setup_chat.is_some() {
                    " [chat self-test]"
                } else if log_scratch.is_some() {
                    " [self-test]"
                } else {
                    ""
                }
            ));
            app.manage(diag_bridge::AppInfo {
                version: env!("CARGO_PKG_VERSION"),
                log_dir: logger.dir().display().to_string(),
            });
            app.manage(Arc::clone(&logger));

            let bridge = telemetry_bridge::TelemetryBridge::start(handle.clone())?;
            app.manage(bridge);
            let client = match &setup_chat {
                Some(chat) => chat.client.clone(),
                None => OllamaClient::default_local(),
            };
            let settings = Arc::new(observatory_chats::SettingsStore::open(&data_dir)?);
            app.manage(chat_bridge::ChatState::open(
                &data_dir,
                Arc::clone(&settings),
                client.clone(),
                Arc::clone(&logger),
            )?);
            app.manage(settings_bridge::SettingsState::new(
                Arc::clone(&settings),
                client.clone(),
            ));
            // 2d-5: side chat, HTML preview (the chat self-test adds its isolation probe),
            // Settings > Usage and Settings > Data.
            let side = side_chat_bridge::SideChatState::open(
                &data_dir,
                Arc::clone(&settings),
                client,
                Arc::clone(&logger),
            )?;
            let usage = usage_service::UsageService::new(
                &data_dir,
                logger.dir(),
                app.path().home_dir().ok(),
            )
            .with_side(side.service());
            let import = import_service::ImportService::new(&data_dir, settings)?
                .with_logger(Arc::clone(&logger));
            app.manage(side);
            app.manage(data_bridge::DataState::new(usage, import));
            app.manage(preview_bridge::PreviewState::new(
                setup_chat.as_ref().map(|c| c.canary.probe_page()),
            ));
            app.manage(telemetry_bridge::SelfTest {
                out: selftest_out.clone().map(Into::into),
                started,
                idle_secs: std::env::var("OBSERVATORY_SELFTEST_IDLE_SECS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0),
                chat: setup_chat.clone(),
            });
            match &selftest_out {
                None => {
                    if let Some(window) = app.get_webview_window("main") {
                        window.show()?;
                    }
                }
                Some(_) => {
                    let idle = app.state::<telemetry_bridge::SelfTest>().idle_secs;
                    let out: PathBuf = selftest_out.clone().map(Into::into).unwrap_or_default();
                    let chat_mode = setup_chat.is_some();
                    std::thread::spawn(move || {
                        std::thread::sleep(SELFTEST_TIMEOUT + Duration::from_secs(idle));
                        eprintln!("self-test timed out: the page never reported");
                        if chat_mode {
                            // The release build has no console: leave the reason in the file.
                            let _ = std::fs::write(
                                &out,
                                "{\"chat_verification\": {\"ok\": false, \"problems\": \
                                 [\"self-test timed out: the page never reported\"]}}",
                            );
                        }
                        handle.exit(2);
                    });
                }
            }
            Ok(())
        })
        .build(context);

    match built {
        Ok(app) => app.run(move |_, event| {
            if let RunEvent::Exit = event {
                applog::info("shutdown");
                if let Some(root) = &cleanup_root {
                    selftest::remove_root(root);
                }
            }
        }),
        Err(error) => {
            eprintln!("Observatory failed to start: {error}");
            std::process::exit(1);
        }
    }
}
