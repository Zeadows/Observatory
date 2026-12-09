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
//! Settings, against a fake Ollama and a temporary data folder (see `diag/selftest.rs`).
//!
//! A local log (`<data dir>/logs/observatory.log`, see `applog.rs`) records start-up,
//! shutdown, errors, chat turn timings and panics, never any message text.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod applog;
mod bridge_util;
mod chat;
mod data;
mod dev;
mod diag;
mod external;
mod preview;
#[cfg(test)]
mod security_tests;
mod settings;
mod side_chat;
mod skills;
mod telemetry;
#[cfg(test)]
mod test_support;
mod uploads;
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
        match diag::selftest::ChatSelfTest::start() {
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
        (selftest_out.is_some() && chat_selftest.is_none()).then(diag::selftest::scratch_root);
    let cleanup_root: Option<PathBuf> = chat_selftest
        .as_ref()
        .map(|c| c.root.clone())
        .or_else(|| log_scratch.clone());
    let setup_chat = chat_selftest.clone();

    let built = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            telemetry::bridge::telemetry_snapshot,
            telemetry::bridge::telemetry_history,
            telemetry::bridge::selftest_report,
            telemetry::bridge::selftest_mode,
            diag::bridge::app_info,
            diag::bridge::log_ui_error,
            chat::bridge::chat_models,
            chat::bridge::chats_list,
            chat::bridge::chat_get,
            chat::bridge::chat_create,
            chat::bridge::chat_rename,
            chat::bridge::chat_delete,
            chat::bridge::chat_send,
            chat::bridge::chat_edit,
            chat::bridge::chat_regenerate,
            chat::bridge::chat_stop,
            chat::bridge::chat_pin,
            chat::bridge::chat_export,
            chat::bridge::chats_delete_all,
            chat::bridge::chat_request_body,
            chat::bridge::chat_lookup_answer,
            chat::bridge::chats_damaged,
            chat::bridge::chat_move_aside,
            settings::bridge::settings_get,
            settings::bridge::settings_save,
            settings::bridge::settings_save_model,
            settings::bridge::models_details,
            settings::bridge::models_loaded,
            settings::bridge::models_unload,
            settings::bridge::open_external,
            uploads::bridge::upload_add,
            uploads::bridge::upload_text,
            uploads::bridge::upload_image,
            uploads::bridge::upload_delete,
            // 2d-5: side chat, HTML preview, Usage, import from LOCAL.
            side_chat::bridge::side_chat_send,
            side_chat::bridge::side_chat_stop,
            preview::bridge::preview_create,
            data::bridge::usage_get,
            data::bridge::import_default_path,
            data::bridge::import_preview,
            data::bridge::import_run,
            data::bridge::open_folder,
            // 2d-3/4: skills and Developer mode.
            skills::bridge::skills_list,
            skills::bridge::skills_audit,
            skills::bridge::skills_switch,
            skills::bridge::skills_save,
            skills::bridge::skills_delete,
            skills::bridge::skills_core,
            dev::bridge::dev_folder_add,
            dev::bridge::dev_folder_remove,
            dev::bridge::dev_browse,
            dev::bridge::dev_attach,
            dev::bridge::dev_pdf_bytes,
        ])
        .register_uri_scheme_protocol(preview::bridge::scheme(), preview::bridge::protocol)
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
            app.manage(diag::bridge::AppInfo {
                version: env!("CARGO_PKG_VERSION"),
                log_dir: logger.dir().display().to_string(),
            });
            app.manage(Arc::clone(&logger));

            let bridge = telemetry::bridge::TelemetryBridge::start(handle.clone())?;
            app.manage(bridge);
            let client = match &setup_chat {
                Some(chat) => chat.client.clone(),
                None => OllamaClient::default_local(),
            };
            let settings = Arc::new(observatory_chats::SettingsStore::open(&data_dir)?);
            app.manage(chat::bridge::ChatState::open(
                &data_dir,
                Arc::clone(&settings),
                client.clone(),
                Arc::clone(&logger),
            )?);
            app.manage(settings::bridge::SettingsState::new(
                Arc::clone(&settings),
                client.clone(),
            ));
            // 2d-5: side chat, HTML preview (the chat self-test adds its isolation probe),
            // Settings > Usage and Settings > Data.
            let side = side_chat::bridge::SideChatState::open(
                &data_dir,
                Arc::clone(&settings),
                client,
                Arc::clone(&logger),
            )?;
            let usage =
                data::usage::UsageService::new(&data_dir, logger.dir(), app.path().home_dir().ok())
                    .with_side(side.service());
            let import = data::import::ImportService::new(&data_dir, settings)?
                .with_logger(Arc::clone(&logger));
            app.manage(side);
            app.manage(data::bridge::DataState::new(usage, import));
            app.manage(preview::bridge::PreviewState::new(
                setup_chat.as_ref().map(|c| c.canary.probe_page()),
            ));
            app.manage(telemetry::bridge::SelfTest {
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
                    let idle = app.state::<telemetry::bridge::SelfTest>().idle_secs;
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
                    diag::selftest::remove_root(root);
                }
            }
        }),
        Err(error) => {
            eprintln!("Observatory failed to start: {error}");
            std::process::exit(1);
        }
    }
}
