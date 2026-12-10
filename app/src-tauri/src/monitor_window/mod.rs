//! S10: the pop-out Monitor, a second small native window that shows the Monitor while the
//! owner chats.
//!
//! - The window (label [`LABEL`]) loads the app's own page, `index.html?view=monitor`, which
//!   starts only the Monitor in a compact layout (`js/popout.js`). It is built here, in Rust,
//!   with the same worker-policy hook as the main window (`worker_csp::apply`), and the app's
//!   CSP reaches it the same way (Tauri adds it to every HTML response).
//! - Its own capability (`capabilities/monitor-window.json`) grants only what that page needs:
//!   listening to events (the `telemetry` samples the Monitor already gets) and six read-only
//!   or window commands (`telemetry_snapshot`, `telemetry_history`, `models_loaded`,
//!   `log_ui_error`, `monitor_window_status`, `monitor_window_set_on_top`). No settings, no
//!   chats, no files, no Ollama writes, no emitting. A test (`security_tests`) keeps it so.
//! - No second sampler: the window listens to the same `telemetry` event as the Monitor page,
//!   and telemetry keeps running while either window can be seen ([`telemetry_should_run`]).
//! - "Always on top" and the last size and position are saved in `settings.json` under
//!   `monitorWindow` (Observatory's own key, written only by the core; see
//!   `Settings::monitor_window`). The position is restored only when it is still on a screen.
//! - Closing the main window closes this one too (`main.rs`, `on_window_event`), so the app
//!   never lives on without its main window. A Monitor that keeps running after Observatory
//!   closes (a tray mode) is a later stage.
//!
//! Every change of the window's state is sent to the pages as the `monitor-window` event, with
//! the same shape as `monitor_window_status` ([`MonitorWindow::status`]).

pub mod bridge;

use crate::applog;
use observatory_chats::{JsonObject, JsonValue, MONITOR_WINDOW, SettingsStore};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, PoisonError};

/// The window's label (and the only window the monitor capability applies to).
pub const LABEL: &str = "monitor";
/// The page it loads: the app's own page in its compact Monitor view.
pub const PAGE: &str = "index.html?view=monitor";
/// The window's title.
pub const TITLE: &str = "Observatory Monitor";
/// Logical size when nothing is remembered.
pub const DEFAULT_SIZE: (u32, u32) = (480, 640);
/// The smallest logical size the compact layout fits in.
pub const MIN_SIZE: (u32, u32) = (360, 300);
/// A remembered size above this (logical) is ignored.
pub const MAX_SIZE: u32 = 8192;
/// Windows parks a minimised window near (-32000, -32000); such a position is never kept.
const PARKED: i32 = -30_000;

/// A position in physical pixels and a size in logical pixels: what is remembered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// A screen's area in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Screen {
    fn contains(&self, x: i64, y: i64) -> bool {
        x >= i64::from(self.x)
            && y >= i64::from(self.y)
            && x < i64::from(self.x) + i64::from(self.width)
            && y < i64::from(self.y) + i64::from(self.height)
    }
}

/// Telemetry runs while the main window or the pop-out Monitor can be seen (neither hidden nor
/// minimised). Without a pop-out this is exactly the old rule: it follows the main window.
pub fn telemetry_should_run(main_seen: bool, monitor_seen: bool) -> bool {
    main_seen || monitor_seen
}

/// Whether a geometry read from the window is worth remembering: not minimised (Windows then
/// reports a parked position or a zero size) and of a sane size.
pub fn worth_keeping(g: &Geometry, minimised: bool) -> bool {
    !minimised
        && g.x > PARKED
        && g.y > PARKED
        && (MIN_SIZE.0..=MAX_SIZE).contains(&g.width)
        && (MIN_SIZE.1..=MAX_SIZE).contains(&g.height)
}

/// The remembered size from the saved object, or the default. Odd or missing values give the
/// default; a size below the minimum is raised to it.
pub fn size_from(saved: &JsonObject) -> (u32, u32) {
    let get = |k: &str| {
        saved
            .get(k)
            .and_then(JsonValue::as_f64)
            .filter(|v| *v >= 1.0 && *v <= f64::from(MAX_SIZE))
            .map(|v| v as u32)
    };
    match (get("width"), get("height")) {
        (Some(w), Some(h)) => (w.max(MIN_SIZE.0), h.max(MIN_SIZE.1)),
        _ => DEFAULT_SIZE,
    }
}

/// The remembered position, only when its title bar would still be on one of `screens`
/// (a screen may have been unplugged since). `None`: let the system place the window.
pub fn position_from(saved: &JsonObject, screens: &[Screen]) -> Option<(i32, i32)> {
    let get = |k: &str| {
        saved
            .get(k)
            .and_then(JsonValue::as_f64)
            .filter(|v| v.abs() <= 100_000.0)
            .map(|v| v as i32)
    };
    let (x, y) = (get("x")?, get("y")?);
    if x <= PARKED || y <= PARKED {
        return None;
    }
    // A point a little inside the top-left corner: the title bar, where the window is grabbed.
    let (gx, gy) = (i64::from(x) + 48, i64::from(y) + 16);
    screens.iter().any(|s| s.contains(gx, gy)).then_some((x, y))
}

/// The pop-out's saved state and its last good geometry this session. Managed Tauri state.
pub struct MonitorWindow {
    store: Arc<SettingsStore>,
    /// The last geometry worth keeping, from the window's move and resize events; written to
    /// `settings.json` when the window closes, so a drag writes nothing.
    last: Mutex<Option<Geometry>>,
}

impl MonitorWindow {
    pub fn new(store: Arc<SettingsStore>) -> Self {
        Self {
            store,
            last: Mutex::new(None),
        }
    }

    /// The saved state, cleaned (defaults when settings can't be read).
    pub fn saved(&self) -> JsonObject {
        self.store
            .get()
            .map(|s| s.monitor_window())
            .unwrap_or_else(|_| observatory_chats::Settings::default().monitor_window())
    }

    /// Whether "always on top" is saved as on.
    pub fn always_on_top(&self) -> bool {
        self.saved().get("alwaysOnTop") == Some(&JsonValue::Bool(true))
    }

    /// What the pages get: `{ open, alwaysOnTop, remembered }`, where `remembered` says a size
    /// or position is saved (Reset then has something to forget).
    pub fn status(&self, open: bool) -> Value {
        let saved = self.saved();
        let remembered = ["x", "y", "width", "height"]
            .iter()
            .any(|k| saved.get(k).is_some_and(|v| *v != JsonValue::Null));
        json!({
            "open": open,
            "alwaysOnTop": saved.get("alwaysOnTop") == Some(&JsonValue::Bool(true)),
            "remembered": remembered,
        })
    }

    /// Saves "always on top".
    pub fn set_always_on_top(&self, on: bool) -> Result<(), String> {
        self.change(|o| {
            o.insert("alwaysOnTop", on);
        })
    }

    /// Reset: "always on top" off and the size and position forgotten.
    pub fn reset(&self) -> Result<(), String> {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.change(|o| {
            o.insert("alwaysOnTop", false);
            for k in ["x", "y", "width", "height"] {
                o.insert(k, JsonValue::Null);
            }
        })
    }

    /// Notes the window's geometry (from a move or resize), if worth keeping.
    pub fn remember(&self, g: Geometry, minimised: bool) {
        if worth_keeping(&g, minimised) {
            *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(g);
        }
    }

    /// Writes the last good geometry to `settings.json` (when the window closes). Nothing
    /// happens when none was seen this session.
    pub fn save_geometry(&self) -> Result<(), String> {
        let Some(g) = *self.last.lock().unwrap_or_else(PoisonError::into_inner) else {
            return Ok(());
        };
        self.change(|o| {
            o.insert("x", i64::from(g.x));
            o.insert("y", i64::from(g.y));
            o.insert("width", i64::from(g.width));
            o.insert("height", i64::from(g.height));
        })
    }

    fn change(&self, f: impl FnOnce(&mut JsonObject)) -> Result<(), String> {
        self.store
            .update(|s| {
                let mut o = s.monitor_window();
                f(&mut o);
                s.set(MONITOR_WINDOW, o);
            })
            .map(|_| ())
            .map_err(|e| {
                applog::info("monitor window: could not save its state");
                format!("Couldn't save the pop-out Monitor's settings. {e}")
            })
    }
}

#[cfg(test)]
mod tests;
