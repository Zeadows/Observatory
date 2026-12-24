//! Observatory desktop app: a Tauri 2 shell over `observatory-core`.
//!
//! The Rust side owns every privileged operation (native telemetry, chat and settings storage,
//! Ollama, and opening checked web links in the default browser).
//! The webview gets data only through the commands registered below, the `telemetry` event and
//! the chat commands' event channels, all limited by `capabilities/default.json`. Plugins: the
//! official single-instance plugin (no commands) and, since S3, the official dialog plugin,
//! used from Rust only for folder pickers (none of its permissions is granted to the webview),
//! and since S8b the official updater plugin, also called from Rust only (`updates/`; the
//! webview gets our narrow `updates_*` commands, never an `updater:*` permission).
//! Since S18a the official global-shortcut plugin, added only once quick ask is turned on and also
//! called from Rust only (`quick_ask/`).
//! No shell, filesystem or HTTP plugin is registered.
//!
//! Lifecycle (`lifecycle/`, review stage S1b): one running instance (a second launch focuses
//! this window and exits), an OS lock on the data folder, start-up faults shown in the window
//! instead of a silent exit, telemetry paused while the window is hidden or minimised, and an
//! orderly shutdown that saves streaming replies as stopped. Every path comes from `paths.rs`.
//!
//! Self-test mode (`OBSERVATORY_SELFTEST_OUT=<file>`): the window stays hidden; once the page
//! has rendered live samples it reports back, the app measures the memory of its whole process
//! tree (including WebView2), writes a JSON report to the file and exits. Used for headless
//! verification and resource measurement without opening a window on the desktop. Both
//! self-tests use a temporary data folder, a temporary WebView profile and the fake Ollama
//! (see `diag/selftest.rs`), and skip the single-instance plugin.
//!
//! Chat self-test (`OBSERVATORY_SELFTEST_CHAT=1` as well): the page also sends a chat and opens
//! Settings, and the app checks what it stored.
//!
//! A local log (`<data dir>/logs/observatory.log`, see `applog/`) records start-up,
//! shutdown, errors, chat turn timings and panics as structured, redacted lines, never any
//! message text.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod applog;
// H0: the bench runner (test-only; run by bench/bench.py, never by the gate).
#[cfg(test)]
mod bench;
mod bridge_util;
mod chat;
mod close_guard;
mod data;
mod dev;
mod diag;
/// S5: the in-session event log (Monitor › Recent events).
mod events;
mod external;
mod game_mode;
mod knowledge;
mod lifecycle;
mod local_ai;
mod mcp;
mod memory;
mod models;
/// S10: the pop-out Monitor window.
mod monitor_window;
mod paths;
mod permissions;
mod preview;
mod quick_ask;
#[cfg(test)]
mod release_tests;
mod remote_ollama;
mod retrieval;
#[cfg(test)]
mod security_tests;
mod settings;
mod side_chat;
mod skills;
mod telemetry;
#[cfg(test)]
mod test_support;
mod tray;
mod updates;
mod uploads;
mod win_fs;
/// S12a: the main window's own title bar on Windows (Snap Layouts over its maximise button).
mod window_frame;
mod worker_csp;
/// S17: workflows, a node graph (Labs).
mod workflows;

use observatory_ollama::OllamaClient;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};

/// How long self-test waits for the page before giving up (idle measurement time is added).
/// The chat self-test's page reports after about 10.5 s on the development machine (S5 with
/// S2b merged: Monitor data ~2 s, side chat and preview isolation ~5.5 s, the S5 retry,
/// compaction and overflow steps ~2 s), so 30 s leaves about three times that; check.ps1
/// prints the page time and its parts on every run.
const SELFTEST_TIMEOUT: Duration = Duration::from_secs(30);

/// The orderly shutdown (at exit, and before an update's installer runs, since the updater
/// plugin then ends the process without an exit event): stop every reply, the side chat and
/// telemetry, then stop the Ollama Observatory started (or leave it running, as the owner
/// chose). Runs once.
fn orderly_shutdown<R: tauri::Runtime>(app: &AppHandle<R>) {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    applog::event(applog::Level::Info, "app", "shutdown", &[]);
    // An update's installer ends the process at once, which would leave the icon behind.
    tray::bridge::remove(app);
    let chat = app.try_state::<chat::bridge::ChatState>();
    let side = app.try_state::<side_chat::bridge::SideChatState>();
    let workflows = app.try_state::<workflows::bridge::WorkflowState>();
    let telemetry = app.try_state::<telemetry::bridge::TelemetryBridge>();
    if let Some(game) = app.try_state::<Arc<game_mode::GameMode>>() {
        game.shutdown();
    }
    lifecycle::shutdown::run(
        chat.as_ref().map(|c| c.service()).as_deref(),
        side.as_ref().map(|s| s.service()).as_deref(),
        workflows.as_ref().map(|w| w.0.as_ref()),
        telemetry.as_ref().map(|t| t.inner()),
    );
    // S8a: only an Ollama that Observatory started is stopped (or left running).
    if let Some(local_ai) = app.try_state::<local_ai::bridge::LocalAiState>() {
        let service = local_ai.service();
        let did = service.supervisor().shutdown(service.stop_on_close());
        applog::event(
            applog::Level::Info,
            "local-ai",
            "shutdown",
            &[("ollama", did.into())],
        );
    }
}

fn main() {
    lifecycle::install_early_panic_hook();
    // S12b: read first, while the Shift key that started us is most likely still down.
    let safe_mode = lifecycle::safe_mode_requested(std::env::args_os());
    let selftest_out = std::env::var_os("OBSERVATORY_SELFTEST_OUT");
    let chat_mode = selftest_out.is_some()
        && std::env::var("OBSERVATORY_SELFTEST_CHAT").is_ok_and(|v| v == "1");
    // Both self-tests run in a temporary folder against the fake Ollama; normal runs never.
    let selftest_env = if selftest_out.is_some() {
        match diag::selftest::ChatSelfTest::start(chat_mode) {
            Ok(env) => Some(Arc::new(env)),
            Err(error) => {
                eprintln!("Could not prepare the self-test: {error}");
                std::process::exit(1);
            }
        }
    } else {
        None
    };
    let started = Instant::now();

    let mut context = tauri::generate_context!();
    // S9: WebKitGTK spells the preview scheme `preview://localhost`; the policy in
    // tauri.conf.json names WebView2's `http://preview.localhost`.
    #[cfg(target_os = "linux")]
    if let Some(tauri::utils::config::Csp::Policy(policy)) =
        &mut context.config_mut().app.security.csp
    {
        *policy = preview::service::app_csp_for_this_webview(policy);
    }
    if let Some(env) = &selftest_env {
        // The page's own storage (cached theme, last tab) goes to the temporary folder too.
        for window in &mut context.config_mut().app.windows {
            window.data_directory = Some(env.webview_dir());
        }
    }
    let cleanup_root: Option<PathBuf> = selftest_env.as_ref().map(|e| e.root.clone());
    let setup_env = selftest_env.clone();

    let mut builder = tauri::Builder::default();
    // D1: the single-instance plugin must be the first one registered. The self-tests skip it
    // so they also run while the owner's app is open.
    if selftest_out.is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            lifecycle::instance::on_second_launch(app);
        }));
    }
    // D3 (S3): the folder dialog for backup, restore and export, used from Rust only
    // (`data/picker.rs`). The webview is granted none of its permissions, so its commands and
    // the `window.alert`/`confirm` replacements its script installs are refused there.
    // tauri-plugin-fs is a dependency of it and is never registered.
    builder = builder.plugin(tauri_plugin_dialog::init());
    // S8b: the updater, configured in tauri.conf.json (`plugins.updater`: the endpoint and the
    // owner's public key) and called from Rust only (`updates/`).
    builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    let built = builder
        .invoke_handler(tauri::generate_handler![
            lifecycle::startup_status,
            telemetry::bridge::telemetry_snapshot,
            telemetry::bridge::telemetry_history,
            telemetry::bridge::selftest_report,
            telemetry::bridge::selftest_mode,
            diag::bridge::app_info,
            diag::bridge::log_ui_error,
            diag::bridge::diag_export,
            diag::bridge::diag_events,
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
            chat::bridge::chat_version_switch,
            chat::bridge::chat_branches,
            chat::bridge::chat_branch_show,
            chat::bridge::chat_branch_files,
            chat::bridge::chat_replay,
            chat::bridge::chat_history_choice,
            chat::bridge::chat_pin,
            chat::bridge::chat_knowledge_set,
            chat::bridge::chat_knowledge_used,
            knowledge::bridge::knowledge_list,
            knowledge::bridge::knowledge_get,
            knowledge::bridge::knowledge_embedding,
            knowledge::bridge::knowledge_create,
            knowledge::bridge::knowledge_rename,
            knowledge::bridge::knowledge_delete,
            knowledge::bridge::knowledge_delete_all,
            knowledge::bridge::knowledge_add,
            knowledge::bridge::knowledge_remove_source,
            knowledge::bridge::knowledge_index,
            knowledge::bridge::knowledge_check,
            knowledge::bridge::knowledge_cancel,
            knowledge::bridge::knowledge_pdf_bytes,
            knowledge::bridge::knowledge_pdf_text,
            // S17: workflows (Labs).
            workflows::bridge::workflow_catalogue,
            workflows::bridge::workflow_list,
            workflows::bridge::workflow_get,
            workflows::bridge::workflow_create,
            workflows::bridge::workflow_save,
            workflows::bridge::workflow_rename,
            workflows::bridge::workflow_duplicate,
            workflows::bridge::workflow_delete,
            workflows::bridge::workflow_delete_all,
            workflows::bridge::workflow_import,
            workflows::bridge::workflow_export,
            workflows::bridge::workflow_pick,
            workflows::bridge::workflow_review,
            workflows::bridge::workflow_run,
            workflows::bridge::workflow_stop,
            workflows::bridge::workflow_status,
            workflows::bridge::workflow_answer,
            workflows::bridge::workflow_record,
            memory::bridge::memory_list,
            memory::bridge::memory_save,
            memory::bridge::memory_pin,
            memory::bridge::memory_delete,
            memory::bridge::memory_forget,
            memory::bridge::memory_export,
            memory::bridge::memory_import,
            memory::bridge::memory_targets,
            chat::bridge::chat_export,
            chat::bridge::chats_delete_all,
            chat::bridge::chat_request_body,
            chat::bridge::chat_lookup_answer,
            chat::bridge::chat_undo,
            chat::bridge::chat_estimate,
            chat::bridge::chat_summarise,
            chat::bridge::chat_compact_now,
            chat::bridge::chat_summary_save,
            chat::bridge::chat_summary_remove,
            chat::bridge::chats_damaged,
            chat::bridge::chat_move_aside,
            settings::bridge::settings_get,
            settings::bridge::settings_save,
            settings::bridge::remote_ollama_save,
            settings::bridge::compatible_server_save,
            settings::bridge::settings_save_model,
            settings::bridge::models_details,
            settings::bridge::models_loaded,
            settings::bridge::models_unload,
            models::bridge::models_installed,
            models::bridge::models_fit_save,
            models::bridge::models_delete,
            models::bridge::models_test,
            models::bridge::models_test_cancel,
            models::bridge::models_discover,
            settings::bridge::open_external,
            // S12b: profiles, and theme and profile files
            settings::bridge::appearance_profiles,
            settings::bridge::appearance_profile_preview,
            settings::bridge::appearance_profile_apply,
            settings::bridge::appearance_export,
            settings::bridge::appearance_import,
            uploads::bridge::upload_add,
            uploads::bridge::upload_text,
            uploads::bridge::upload_image,
            uploads::bridge::upload_delete,
            // 2d-5: side chat, HTML preview, Usage.
            side_chat::bridge::side_chat_destination,
            side_chat::bridge::side_chat_send,
            side_chat::bridge::side_chat_stop,
            preview::bridge::preview_create,
            data::bridge::usage_get,
            data::bridge::open_folder,
            // S3: import cancel, backup, restore and the trash.
            data::bridge::backup_status,
            data::bridge::backup_create,
            data::bridge::restore_check,
            data::bridge::restore_stage,
            data::bridge::restore_cancel,
            data::bridge::trash_list,
            data::bridge::trash_restore,
            data::bridge::trash_delete,
            data::bridge::trash_restore_all,
            data::bridge::trash_empty,
            data::bridge::recovery_get,
            data::bridge::recovery_clean_checkpoints,
            data::bridge::command_caches_clear,
            data::bridge::recovery_clean_vectors,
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
            // S2b: the permission engine (profiles, saved rules, "Ask before each lookup")
            mcp::bridge::mcp_get,
            mcp::bridge::mcp_pick,
            mcp::bridge::mcp_save,
            mcp::bridge::mcp_action,
            mcp::bridge::mcp_set_tool,
            mcp::bridge::mcp_tool_definition,
            mcp::bridge::mcp_set_chat,
            permissions::bridge::permissions_get,
            permissions::bridge::permission_set_mode,
            permissions::bridge::chat_set_effort,
            permissions::bridge::permission_revoke_test_trust,
            permissions::bridge::permission_set_profile,
            permissions::bridge::permission_set_ask,
            permissions::bridge::permission_set_edit_approval,
            permissions::bridge::permission_command_rules,
            permissions::bridge::permission_rule_remove,
            permissions::bridge::permission_rules_reset,
            // S8a: the Local AI control, the setup's system check and model downloads.
            local_ai::bridge::local_ai_status,
            local_ai::bridge::local_ai_start,
            local_ai::bridge::local_ai_stop,
            local_ai::bridge::setup_check,
            local_ai::bridge::models_pull,
            local_ai::bridge::models_pull_cancel,
            // S8b: the one-click Ollama install and "Allow an unsigned Ollama".
            local_ai::bridge::ollama_install,
            local_ai::bridge::ollama_install_cancel,
            local_ai::bridge::local_ai_allow_unsigned,
            // S8b: updates (the plugin is called from Rust only).
            updates::bridge::updates_status,
            updates::bridge::updates_check,
            updates::bridge::updates_download,
            updates::bridge::updates_cancel,
            updates::bridge::updates_install,
            // S10: the pop-out Monitor window.
            monitor_window::bridge::monitor_window_open,
            monitor_window::bridge::monitor_window_status,
            monitor_window::bridge::monitor_window_set_on_top,
            monitor_window::bridge::monitor_window_reset,
            // Polish C: unsaved text holds a close of the main window.
            close_guard::close_guard_set,
            close_guard::close_guard_close,
            // S18a: the tray, Quit, and quick ask (settings and opening it).
            tray::bridge::tray_status,
            tray::bridge::tray_set,
            tray::bridge::tray_first_close,
            tray::bridge::app_quit,
            quick_ask::bridge::quick_ask_settings,
            quick_ask::bridge::quick_ask_set,
            quick_ask::bridge::quick_ask_shortcut,
            quick_ask::bridge::quick_ask_open,
            // S18a: for the quick ask box only (capabilities/quick-ask.json).
            quick_ask::bridge::quick_ask_state,
            quick_ask::bridge::quick_ask_send,
            quick_ask::bridge::quick_ask_stop,
            quick_ask::bridge::quick_ask_hide,
            quick_ask::bridge::quick_ask_fit,
            quick_ask::bridge::quick_ask_open_chat,
        ])
        .manage(close_guard::CloseGuard::default())
        .register_uri_scheme_protocol(preview::bridge::scheme(), preview::bridge::protocol)
        .on_window_event(|window, event| {
            close_guard::on_window_event(window, event);
            if matches!(
                event,
                WindowEvent::Resized(_) | WindowEvent::Focused(_) | WindowEvent::Moved(_)
            ) {
                lifecycle::window_visibility_changed(window, false);
            }
            // S10: the pop-out Monitor (its size and position, and it closes with the main
            // window); telemetry pauses again once it is gone and the main window can't be seen.
            monitor_window::bridge::on_window_event(window, event);
            // S18a: the quick ask box hides when it is left; it and the tray icon go with the
            // main window.
            quick_ask::window::on_window_event(window, event);
            tray::bridge::on_window_event(window, event);
            // S12a: the Snap Layouts overlay follows the main window's maximise button.
            #[cfg(windows)]
            if window.label() == "main"
                && matches!(
                    event,
                    WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }
                )
            {
                window_frame::reposition();
            }
            if matches!(event, WindowEvent::Destroyed) && window.label() == monitor_window::LABEL {
                lifecycle::window_visibility_changed(window, true);
            }
        })
        .setup(move |app| {
            // Built here, not by Tauri, so every worker gets its own strict CSP (03 F5).
            worker_csp::create_main_window(app)?;
            let handle = app.handle().clone();
            // Chats, settings and the log live in Observatory's own data folder, never in
            // LOCAL's. The self-tests use a temporary folder and the fake Ollama.
            let data_dir = match &setup_env {
                Some(env) => Ok(env.data_dir.clone()),
                None => app.path().app_data_dir().map_err(|e| e.to_string()),
            };
            let client = match &setup_env {
                Some(env) => env.client.clone(),
                None => OllamaClient::default_local(),
            };
            // The folder dialog (Rust only); the self-tests never open one.
            let picker: Arc<dyn data::picker::FolderPicker> = if setup_env.is_some() {
                Arc::new(data::picker::NoPicker)
            } else {
                Arc::new(data::picker::NativePicker::new(handle.clone()))
            };
            // S2b: raising a permission is confirmed in a native dialog shown by Rust (Cancel is
            // the default button); the self-tests never open one, so every raise is refused.
            let confirmer: Arc<dyn permissions::confirm::Confirmer> = if setup_env.is_some() {
                Arc::new(permissions::confirm::NoDialog)
            } else {
                Arc::new(permissions::confirm::NativeConfirmer::new(handle.clone()))
            };
            let started_up = lifecycle::startup::start(
                data_dir,
                &client,
                app.path().home_dir().ok(),
                &paths::fallback_log_base(),
                picker,
                confirmer,
            );
            let mut started_up = match started_up {
                Ok(s) => s,
                Err(fault) => {
                    // Not even a temporary log can be written: the window still says why.
                    eprintln!("{}", fault.log_line());
                    app.manage(lifecycle::startup::StartupStatus {
                        fatal: Some(fault),
                        ..Default::default()
                    });
                    if selftest_out.is_none()
                        && let Some(window) = app.get_webview_window("main")
                    {
                        window.show()?;
                    } else if selftest_out.is_some() {
                        handle.exit(2);
                    }
                    return Ok(());
                }
            };
            let logger = Arc::clone(&started_up.logger);
            applog::install(&logger);
            applog::install_panic_hook(&logger);
            let mode = match (&setup_env, chat_mode) {
                (Some(_), true) => "chat-self-test",
                (Some(_), false) => "self-test",
                (None, _) => "normal",
            };
            let data = started_up.paths.as_ref().map(|p| p.data.as_path());
            applog::startup(&logger, data, mode);
            if let Some(fault) = &started_up.status.fatal {
                fault.log_to(&logger, applog::Level::Error);
            }
            for warning in &started_up.status.warnings {
                warning.log_to(&logger, applog::Level::Warn);
            }
            // S12b: safe mode (Shift held at start, or `--safe-mode`); never in a self-test.
            started_up.status.safe_mode = safe_mode && setup_env.is_none();
            if started_up.status.safe_mode {
                applog::info("start-up: safe mode, custom CSS and the custom theme stay off");
            }
            // The diagnostics export goes to the data folder's `exports` (from `AppPaths`), or
            // beside the fallback log when the data folder is unknown or must not be touched.
            let export_paths = match &started_up.paths {
                Some(p) if started_up.status.fatal.is_none() => p.clone(),
                _ => paths::AppPaths::under(paths::fallback_log_base()),
            };
            app.manage(diag::bridge::AppInfo::new(&logger, &export_paths));
            app.manage(Arc::clone(&logger));
            if let Some(lock) = started_up.lock.take() {
                logger.info(
                    "app",
                    "data lock held",
                    &[("path", applog::path(lock.path()))],
                );
                app.manage(lock);
            }
            if let Some(services) = started_up.services.take() {
                if let Some(paths) = &started_up.paths {
                    dev::commands::sandbox::start(paths.sandbox.clone());
                }
                let chat = services.chat.service();
                let side = services.side.service();
                let workflows = Arc::clone(&services.workflows);
                // S17: a run's progress reaches the page as the `workflow-run` event.
                let emitter = handle.clone();
                workflows.set_emit(Arc::new(move |event| {
                    let _ = emitter.emit("workflow-run", event);
                }));
                let game = Arc::clone(&chat.game);
                let _ = side.game.set(Arc::clone(&game));
                if setup_env.is_none() {
                    let emitter = handle.clone();
                    game.start(
                        Arc::clone(&services.settings),
                        client.clone(),
                        move |report| {
                            let game_on = report.status.active();
                            let _ = emitter.emit("game-mode", report);
                            if game_on {
                                quick_ask::window::leave(&emitter); // never left on top of a game
                            }
                        },
                    );
                }
                app.manage(Arc::clone(&game));
                match telemetry::bridge::TelemetryBridge::start(handle.clone(), Arc::clone(&game)) {
                    Ok(bridge) => {
                        let _ = services.chat.service().gpu.set(bridge.gpu_reader());
                        app.manage(bridge);
                    }
                    Err(e) => {
                        let fault = lifecycle::startup::Fault::telemetry(&e);
                        fault.log_to(&logger, applog::Level::Warn);
                        started_up.status.warnings.push(fault);
                    }
                }
                // S8a: Local AI. Its state changes reach the page as the `local-ai` event.
                let emitter = handle.clone();
                // The self-tests look only in their temporary folder, never at this PC's
                // install folders.
                let env = match &setup_env {
                    Some(env) => local_ai::selftest_env(&env.root),
                    None => local_ai::detect::Env::from_process(
                        app.path().local_data_dir().ok(),
                        app.path().home_dir().ok(),
                    ),
                };
                let local_ai = local_ai::build(
                    client.clone(),
                    Arc::clone(&services.settings),
                    env,
                    setup_env.is_some(),
                    started_up.paths.as_ref().map(|p| p.downloads.clone()),
                    Box::new(move |status| {
                        let _ = emitter.emit("local-ai", status);
                    }),
                );
                // "Start local AI when Observatory opens" (never in the self-tests).
                if setup_env.is_none() && local_ai.start_on_open() {
                    let starter = Arc::clone(&local_ai);
                    std::thread::spawn(move || {
                        starter.start();
                    });
                }
                let model_claims = local_ai.claims();
                let supervisor = Arc::clone(local_ai.supervisor());
                app.manage(local_ai::bridge::LocalAiState::new(local_ai));
                if let Some(paths) = &started_up.paths {
                    let readings = app
                        .try_state::<telemetry::bridge::TelemetryBridge>()
                        .map(|bridge| (bridge.snapshot_reader(), bridge.gpu_reader()));
                    let library = Arc::new(
                        models::service::ModelLibrary::new(
                            client.clone(),
                            paths.model_tests.clone(),
                        )
                        .with_settings(Arc::clone(&services.settings))
                        .with_game_mode(game)
                        .with_claims(model_claims)
                        .with_fit(models::fit::Fit::new(readings, supervisor))
                        .with_reply_check(Box::new(move || {
                            chat.any_busy() || side.is_busy() || workflows.is_busy()
                        })),
                    );
                    if setup_env.is_none() {
                        let library = Arc::clone(&library);
                        std::thread::spawn(move || {
                            // Give the existing Monitor readers time to publish their first sample.
                            std::thread::sleep(std::time::Duration::from_secs(2));
                            library.fit_on_startup();
                        });
                    }
                    app.manage(library);
                }
                // S8b: updates. The self-tests never check (their source refuses).
                let update_emitter = handle.clone();
                let source: Arc<dyn updates::service::Source> = if setup_env.is_some() {
                    Arc::new(updates::service::NoSource)
                } else {
                    let exiting = handle.clone();
                    Arc::new(updates::plugin::PluginSource::new(
                        handle.clone(),
                        Arc::new(move || orderly_shutdown(&exiting)),
                    ))
                };
                let updates = Arc::new(updates::service::UpdateService::new(
                    source,
                    Arc::clone(&services.settings),
                    app.package_info().version.to_string(),
                    Box::new(move |status| {
                        let _ = update_emitter.emit("updates", status);
                    }),
                ));
                if setup_env.is_none() {
                    // A few seconds after start-up, so the window is up first. Nothing at all
                    // when updates are off or the owner hasn't been told yet.
                    let checker = Arc::clone(&updates);
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(5));
                        let did = checker.on_startup();
                        applog::event(
                            applog::Level::Info,
                            "updates",
                            "start-up",
                            &[("did", did.into())],
                        );
                    });
                }
                app.manage(updates::bridge::UpdatesState::new(updates));
                // S10: the pop-out Monitor's saved state (always on top, size and position).
                app.manage(monitor_window::MonitorWindow::new(Arc::clone(
                    &services.settings,
                )));
                app.manage(quick_ask::window::QuickBox::default());
                app.manage(quick_ask::QuickAsk::new(
                    Arc::clone(&services.settings),
                    Box::new(quick_ask::system::System(handle.clone())),
                ));
                app.manage(tray::bridge::Tray::<tauri::Wry>::new(
                    Arc::clone(&services.settings),
                    client.clone(),
                ));
                app.manage(services.chat);
                app.manage(services.settings_state);
                app.manage(services.side);
                app.manage(services.data);
                app.manage(workflows::bridge::WorkflowState(services.workflows));
                // The chat self-test adds its preview isolation probe.
                app.manage(preview::bridge::PreviewState::new(
                    setup_env
                        .as_ref()
                        .filter(|_| chat_mode)
                        .map(|env| env.canary.probe_page()),
                ));
            }
            app.manage(started_up.status);
            app.manage(telemetry::bridge::SelfTest {
                out: selftest_out.clone().map(Into::into),
                started,
                idle_secs: std::env::var("OBSERVATORY_SELFTEST_IDLE_SECS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0),
                env: setup_env.clone(),
                chat: chat_mode,
                hidden_idle: std::env::var("OBSERVATORY_SELFTEST_HIDDEN_IDLE")
                    .is_ok_and(|v| v == "1"),
            });
            match &selftest_out {
                None => {
                    // S18a: the quick ask shortcut and the tray icon, each only when it was
                    // turned on. Both wait for this thread, so they have their own.
                    let starter = handle.clone();
                    std::thread::spawn(move || {
                        if let Some(quick) = starter.try_state::<quick_ask::QuickAsk>() {
                            quick.start();
                        }
                        tray::bridge::apply(&starter);
                    });
                    // Shown even after a fatal fault: the page then explains it.
                    if let Some(window) = app.get_webview_window("main") {
                        window.show()?;
                    }
                }
                Some(_) => {
                    // S9, Linux: WebKitGTK treats the page of a window that was never shown as
                    // hidden (`document.hidden`), so the page pauses and never reports. The CI
                    // script runs the self-tests on a virtual display nobody sees (xvfb) and
                    // asks for the window there with this variable; nothing else sets it.
                    #[cfg(target_os = "linux")]
                    if std::env::var("OBSERVATORY_SELFTEST_SHOW_ON_VIRTUAL_DISPLAY")
                        .is_ok_and(|v| v == "1")
                        && let Some(window) = app.get_webview_window("main")
                    {
                        window.show()?;
                    }
                    let idle = app.state::<telemetry::bridge::SelfTest>().idle_secs;
                    let out: PathBuf = selftest_out.clone().map(Into::into).unwrap_or_default();
                    // The self-test's own (temporary, redacted) log, shown when it times out so
                    // a headless run says why (S9: the Linux CI job has no other window on it).
                    let log_file = setup_env
                        .as_ref()
                        .map(|env| env.data_dir.join("logs").join("observatory.log"));
                    std::thread::spawn(move || {
                        std::thread::sleep(SELFTEST_TIMEOUT + Duration::from_secs(idle));
                        eprintln!("self-test timed out: the page never reported");
                        if let Some(text) = log_file.and_then(|f| std::fs::read_to_string(f).ok()) {
                            let lines: Vec<&str> = text.lines().collect();
                            eprintln!("the self-test's log (last {} lines):", lines.len().min(60));
                            for line in &lines[lines.len().saturating_sub(60)..] {
                                eprintln!("  {line}");
                            }
                        }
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
        Ok(app) => app.run(move |app, event| match event {
            RunEvent::ExitRequested { code, .. } => {
                applog::event(
                    applog::Level::Info,
                    "app",
                    "exit requested",
                    &[(
                        "code",
                        code.map_or_else(|| "-".to_owned(), |c| c.to_string())
                            .into(),
                    )],
                );
            }
            RunEvent::Exit => {
                orderly_shutdown(app);
                if let Some(root) = &cleanup_root {
                    diag::selftest::remove_root(root);
                }
            }
            _ => {}
        }),
        Err(error) => {
            eprintln!("Observatory failed to start: {error}");
            applog::event(
                applog::Level::Error,
                "app",
                "failed to start",
                &[("error", applog::text(error))],
            );
            std::process::exit(1);
        }
    }
}
