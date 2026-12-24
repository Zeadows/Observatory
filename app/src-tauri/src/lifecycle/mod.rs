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

/// S12b: the argument that starts Observatory in safe mode (on every system; on Linux it is the
/// way, since the Shift key can't be read before the window exists).
pub const SAFE_MODE_ARG: &str = "--safe-mode";

/// S12b: safe mode: Shift held down while Observatory starts (Windows), or `--safe-mode`.
/// The page then leaves custom CSS and the custom theme off and says so (a banner with "Turn
/// custom CSS off" and "Keep for this session").
pub fn safe_mode_requested(args: impl IntoIterator<Item = std::ffi::OsString>) -> bool {
    args.into_iter().skip(1).any(|a| a == SAFE_MODE_ARG) || shift_held()
}

/// Whether either Shift key is down now (read once, at start).
#[cfg(windows)]
fn shift_held() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
    // SAFETY: GetAsyncKeyState only reads the key's state; any virtual-key code is accepted.
    // The high bit (a negative result) means the key is down.
    unsafe { GetAsyncKeyState(i32::from(VK_SHIFT)) < 0 }
}

#[cfg(not(windows))]
fn shift_held() -> bool {
    false
}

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
            // Location and kind only; the message text only with verbose logging (D19).
            applog::log_panic(&logger, "panic before the log was open", info);
        }
        default(info);
    }));
}

/// Pauses telemetry (the sampler and nvidia-smi, not just the drawing) while the main window is
/// hidden or minimised, and resumes it when the window can be seen again (report 04 F6).
/// Called on the window's resize, focus and move events: Windows reports minimise and restore
/// as a resize. The self-tests keep their hidden window sampling.
///
/// S10: while the pop-out Monitor is open and can be seen, telemetry keeps running even with
/// the main window minimised (`monitor_window::telemetry_should_run`); its events (and its
/// closing, `closing: true`) are handled here too. Without a pop-out nothing changed.
pub fn window_visibility_changed<R: Runtime>(window: &Window<R>, closing: bool) {
    let label = window.label();
    if label != "main" && label != crate::monitor_window::LABEL {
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
    let seen_now = |w: &tauri::WebviewWindow<R>| {
        w.is_visible().unwrap_or(true) && !w.is_minimized().unwrap_or(false)
    };
    let app = window.app_handle();
    let main_seen = app.get_webview_window("main").is_some_and(|w| seen_now(&w));
    let monitor_seen = !(closing && label == crate::monitor_window::LABEL)
        && app
            .get_webview_window(crate::monitor_window::LABEL)
            .is_some_and(|w| seen_now(&w));
    let seen = crate::monitor_window::telemetry_should_run(main_seen, monitor_seen);
    if bridge.set_paused(!seen) {
        applog::info(if seen {
            "telemetry: resumed (window shown)"
        } else {
            "telemetry: paused while the window is hidden or minimised"
        });
    }
}

/// What the page asks before anything else: whether start-up failed and why, and any notices
/// (S9: and which system this is, so the pages can word things for it).
#[tauri::command]
pub fn startup_status(status: State<'_, StartupStatus>) -> StartupStatus {
    StartupStatus {
        platform: crate::diag::bridge::PLATFORM,
        command_access: crate::dev::commands::sandbox::access().json(),
        ..status.inner().clone()
    }
}
