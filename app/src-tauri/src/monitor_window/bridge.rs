//! S10: the pop-out Monitor's commands and window glue (see the module docs in `mod.rs`).
//!
//! The commands are `async` because building a window from a synchronous command can deadlock
//! on Windows (the command would run on the thread that has to create the window).

use super::{
    DEFAULT_SIZE, Geometry, LABEL, MIN_SIZE, MonitorWindow, PAGE, Screen, TITLE, position_from,
    size_from,
};
use crate::applog;
use serde_json::Value;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, Runtime, State, WebviewUrl,
    WebviewWindowBuilder, Window, WindowEvent,
};

/// The event every state change is sent as (same shape as `monitor_window_status`).
pub const EVENT: &str = "monitor-window";

fn is_open<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.get_webview_window(LABEL).is_some()
}

fn announce<R: Runtime>(app: &AppHandle<R>, state: &MonitorWindow, open: bool) {
    let _ = app.emit(EVENT, state.status(open));
}

/// The screens as the system reports them now (empty when it can't say).
fn screens<R: Runtime>(app: &AppHandle<R>) -> Vec<Screen> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| Screen {
            x: m.position().x,
            y: m.position().y,
            width: m.size().width,
            height: m.size().height,
        })
        .collect()
}

/// Opens the pop-out Monitor, or brings it forward when it is already open.
pub fn open<R: Runtime>(app: &AppHandle<R>, state: &MonitorWindow) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(LABEL) {
        let failed = crate::lifecycle::instance::bring_to_front(&window);
        if !failed.is_empty() {
            applog::info(&format!(
                "monitor window: could not bring it forward ({})",
                failed.join("; ")
            ));
        }
        return Ok(());
    }
    let saved = state.saved();
    let (width, height) = size_from(&saved);
    let mut builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(PAGE.into()))
        .title(TITLE)
        .inner_size(f64::from(width), f64::from(height))
        .min_inner_size(f64::from(MIN_SIZE.0), f64::from(MIN_SIZE.1))
        .always_on_top(state.always_on_top())
        .visible(false)
        .disable_drag_drop_handler()
        // The same strict policy for any worker as the main window (worker_csp.rs).
        .on_web_resource_request(crate::worker_csp::apply);
    // The WebView's profile must be the main window's (the self-tests use a temporary one).
    if let Some(dir) = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .and_then(|w| w.data_directory.clone())
    {
        builder = builder.data_directory(dir);
    }
    let window = builder.build().map_err(|e| {
        applog::info(&format!("monitor window: could not open ({e})"));
        "Couldn't open the pop-out Monitor. Try again; the log file has the details.".to_owned()
    })?;
    match position_from(&saved, &screens(app)) {
        Some((x, y)) => {
            let _ = window.set_position(PhysicalPosition::new(x, y));
        }
        None => {
            let _ = window.center();
        }
    }
    window
        .show()
        .and_then(|()| window.set_focus())
        .map_err(|e| {
            applog::info(&format!("monitor window: could not show it ({e})"));
            "Couldn't show the pop-out Monitor. Try again; the log file has the details.".to_owned()
        })?;
    announce(app, state, true);
    Ok(())
}

/// Applies "always on top" to the open window (if any) and saves it.
pub fn set_on_top<R: Runtime>(
    app: &AppHandle<R>,
    state: &MonitorWindow,
    on: bool,
) -> Result<(), String> {
    state.set_always_on_top(on)?;
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.set_always_on_top(on);
    }
    announce(app, state, is_open(app));
    Ok(())
}

/// Reset: "always on top" off, size and position forgotten; an open window goes back to the
/// default size in the middle of its screen.
pub fn reset<R: Runtime>(app: &AppHandle<R>, state: &MonitorWindow) -> Result<(), String> {
    state.reset()?;
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.set_always_on_top(false);
        let _ = window.set_size(LogicalSize::new(
            f64::from(DEFAULT_SIZE.0),
            f64::from(DEFAULT_SIZE.1),
        ));
        let _ = window.center();
    }
    announce(app, state, is_open(app));
    Ok(())
}

/// The window's geometry now (position in physical pixels, size in logical ones) and whether
/// it is minimised.
fn geometry<R: Runtime>(window: &Window<R>) -> Option<(Geometry, bool)> {
    let pos = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    let scale = window.scale_factor().ok().filter(|s| *s > 0.0)?;
    let minimised = window.is_minimized().unwrap_or(false);
    Some((
        Geometry {
            x: pos.x,
            y: pos.y,
            width: (f64::from(size.width) / scale).round() as u32,
            height: (f64::from(size.height) / scale).round() as u32,
        },
        minimised,
    ))
}

fn save_geometry(state: &MonitorWindow) {
    if let Err(e) = state.save_geometry() {
        applog::info(&format!("monitor window: {e}"));
    }
}

/// Window events that concern the pop-out (called from `main.rs` for every window): its
/// moves and resizes are noted, its size and position saved when it closes, and closing the
/// main window closes it too.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    let app = window.app_handle();
    let Some(state) = app.try_state::<MonitorWindow>() else {
        return;
    };
    match window.label() {
        LABEL => match event {
            WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                if let Some((g, minimised)) = geometry(window) {
                    state.remember(g, minimised);
                }
            }
            WindowEvent::CloseRequested { .. } => save_geometry(&state),
            WindowEvent::Destroyed => announce(app, &state, false),
            _ => {}
        },
        "main" => {
            if matches!(event, WindowEvent::Destroyed)
                && let Some(monitor) = app.get_webview_window(LABEL)
            {
                // The app never lives on in the pop-out alone.
                save_geometry(&state);
                let _ = monitor.destroy();
            }
        }
        _ => {}
    }
}

/// Opens the pop-out Monitor (or brings it forward). Returns its status.
#[tauri::command]
pub async fn monitor_window_open(
    app: AppHandle,
    state: State<'_, MonitorWindow>,
) -> Result<Value, String> {
    let result = open(&app, &state).map(|()| state.status(true));
    applog::logged("monitor_window_open", result)
}

/// `{ open, alwaysOnTop, remembered }`.
#[tauri::command]
pub async fn monitor_window_status(
    app: AppHandle,
    state: State<'_, MonitorWindow>,
) -> Result<Value, String> {
    Ok(state.status(is_open(&app)))
}

/// Turns "always on top" on or off (saved; applied to the open window). Returns the status.
#[tauri::command]
pub async fn monitor_window_set_on_top(
    app: AppHandle,
    state: State<'_, MonitorWindow>,
    on: bool,
) -> Result<Value, String> {
    let result = set_on_top(&app, &state, on).map(|()| state.status(is_open(&app)));
    applog::logged("monitor_window_set_on_top", result)
}

/// Reset: "always on top" off and the remembered size and position forgotten. Returns the
/// status.
#[tauri::command]
pub async fn monitor_window_reset(
    app: AppHandle,
    state: State<'_, MonitorWindow>,
) -> Result<Value, String> {
    let result = reset(&app, &state).map(|()| state.status(is_open(&app)));
    applog::logged("monitor_window_reset", result)
}
