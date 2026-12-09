//! The app's life from launch to exit (review stage S1b): one instance (`instance`), the data
//! lock (`lock`), start-up without silent failures (`startup`), the early panic hook, telemetry
//! paused while the window can't be seen, and orderly shutdown (`shutdown`).

pub mod instance;
pub mod lock;
pub mod shutdown;
pub mod startup;

use crate::applog::{self, Logger};
use crate::telemetry::bridge::{SelfTest, TelemetryBridge};
use startup::StartupStatus;
use tauri::{Manager, Runtime, State, Window};

/// Installed first in `main()`: a panic before the log is open (or while it can't be) is
/// written to the fallback log, `%TEMP%\Observatory\logs`. Once `applog::install_panic_hook`
/// runs in setup it logs to the real log and then calls this hook, which only passes the panic
/// on to Rust's default hook (stderr).
pub fn install_early_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if applog::global().is_none()
            && let Ok(logger) = Logger::open(&crate::paths::fallback_log_base())
        {
            let location = info
                .location()
                .map_or_else(|| "-".to_owned(), |l| format!("{}:{}", l.file(), l.line()));
            let payload = info.payload();
            let text = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "(no message)".to_owned());
            logger.error(
                "app",
                "panic before the log was open",
                &[
                    (
                        "thread",
                        std::thread::current().name().unwrap_or("unnamed").into(),
                    ),
                    ("at", location.into()),
                    ("message", applog::text(text)),
                ],
            );
        }
        default(info);
    }));
}

/// Pauses telemetry (the sampler and nvidia-smi, not just the drawing) while the main window is
/// hidden or minimised, and resumes it when the window can be seen again (report 04 F6).
/// Called on the window's resize, focus and move events: Windows reports minimise and restore
/// as a resize. The self-tests keep their hidden window sampling.
pub fn window_visibility_changed<R: Runtime>(window: &Window<R>) {
    if window.label() != "main" {
        return;
    }
    if window
        .try_state::<SelfTest>()
        .is_some_and(|s| s.out.is_some())
    {
        return;
    }
    let Some(bridge) = window.try_state::<TelemetryBridge>() else {
        return;
    };
    let seen = window.is_visible().unwrap_or(true) && !window.is_minimized().unwrap_or(false);
    if bridge.set_paused(!seen) {
        applog::info(if seen {
            "telemetry: resumed (window shown)"
        } else {
            "telemetry: paused while the window is hidden or minimised"
        });
    }
}

/// What the page asks before anything else: whether start-up failed and why, and any notices.
#[tauri::command]
pub fn startup_status(status: State<'_, StartupStatus>) -> StartupStatus {
    status.inner().clone()
}
