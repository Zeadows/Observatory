//! The quick ask box: a small frameless window above the others.
//!
//! Made the first time it is asked for, then hidden and shown again, so the shortcut answers at
//! once. It only ever appears because it was asked for: a reply that finishes never shows it.
//! It is destroyed when quick ask is turned off and when the main window closes for good.

use super::QuickAsk;
use crate::applog;
use crate::chat::bridge::ChatState;
use crate::game_mode::GameMode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, Runtime, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, Window, WindowEvent,
};

pub const LABEL: &str = "quick";
/// Its own small page, which loads only what the box needs.
pub const PAGE: &str = "quick.html";
/// Sent to the box each time it is shown, so it takes the focus and asks for what may have changed.
pub const SHOWN: &str = "quick-ask-shown";

/// Logical pixels.
const WIDTH: f64 = 640.0;
const FIRST_HEIGHT: f64 = 132.0;
const MARGIN: f64 = 16.0;
/// How far down the screen its top edge sits, and the most of the screen it may cover.
const TOP: f64 = 0.16;
const MOST: f64 = 0.62;
/// A picker or a message box can take the focus for a moment without the box being left.
const SETTLE: Duration = Duration::from_millis(150);

/// Managed state: the reply the box waits for, which keeps it open when it loses the focus.
#[derive(Default)]
pub struct QuickBox(Mutex<Waiting>);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Waiting {
    #[default]
    Nothing,
    /// A question is being checked and saved.
    Sending,
    /// A reply is being written in this chat.
    Reply(String),
}

impl QuickBox {
    fn set(&self, waiting: Waiting) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = waiting;
    }

    pub fn sending(&self) {
        self.set(Waiting::Sending);
    }

    pub fn replying(&self, chat: &str) {
        self.set(Waiting::Reply(chat.to_owned()));
    }

    pub fn done(&self) {
        self.set(Waiting::Nothing);
    }

    /// Whether the box may hide because something else got the focus.
    fn may_hide(&self, is_busy: impl Fn(&str) -> bool) -> bool {
        match &*self.0.lock().unwrap_or_else(PoisonError::into_inner) {
            Waiting::Nothing => true,
            Waiting::Sending => false,
            Waiting::Reply(chat) => !is_busy(chat),
        }
    }
}

/// A screen's usable area in physical pixels, and its scale.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    scale: f64,
}

/// Where the box goes on `area`: its top-left corner (physical) and its width (logical).
fn place(area: Area) -> (i32, i32, f64) {
    let scale = if area.scale > 0.0 { area.scale } else { 1.0 };
    let width = WIDTH
        .min(f64::from(area.width) / scale - 2.0 * MARGIN)
        .max(280.0);
    let left = (f64::from(area.width) - width * scale) / 2.0;
    (
        area.x + left.round() as i32,
        area.y + (f64::from(area.height) * TOP).round() as i32,
        width,
    )
}

/// The height the page asked for, kept between one line and most of the screen (logical).
fn fit(wanted: f64, area: Option<Area>) -> f64 {
    let most = area.map_or(560.0, |a| {
        f64::from(a.height) / if a.scale > 0.0 { a.scale } else { 1.0 } * MOST
    });
    let wanted = if wanted.is_finite() {
        wanted
    } else {
        FIRST_HEIGHT
    };
    wanted.min(most).max(96.0)
}

fn area_of(monitor: &tauri::Monitor) -> Area {
    let work = monitor.work_area();
    Area {
        x: work.position.x,
        y: work.position.y,
        width: work.size.width,
        height: work.size.height,
        scale: monitor.scale_factor(),
    }
}

/// The screen the pointer is on, else the main one.
fn screen<R: Runtime>(app: &AppHandle<R>) -> Option<Area> {
    let pointer = app
        .cursor_position()
        .ok()
        .and_then(|at| app.monitor_from_point(at.x, at.y).ok().flatten());
    pointer
        .or_else(|| app.primary_monitor().ok().flatten())
        .as_ref()
        .map(area_of)
}

/// Opens the box, or hides it when it is already in front. Never waits, so the shortcut's
/// handler can call it on the main thread, where making a window would block.
pub fn toggle<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    std::thread::spawn(move || {
        let front = app
            .get_webview_window(LABEL)
            .is_some_and(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false));
        if front {
            hide(&app);
        } else {
            let _ = open(&app);
        }
    });
}

/// Shows the box with the cursor in it. Not for the main thread.
pub fn open<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    if !app.try_state::<QuickAsk>().is_some_and(|q| q.is_on()) {
        return Err("Quick ask is off. Settings › General turns it on.".to_owned());
    }
    let result = show(app);
    applog::logged(
        "quick_ask_open",
        result.map_err(|e| {
            format!(
                "Couldn't open the quick ask box ({e}). Try again; the log file has the details."
            )
        }),
    )
}

fn show<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    // One at a time: two quick presses must not make two windows.
    static OPENING: Mutex<()> = Mutex::new(());
    let _opening = OPENING.lock().unwrap_or_else(PoisonError::into_inner);
    let say = |e: tauri::Error| e.to_string();
    let window = match app.get_webview_window(LABEL) {
        Some(window) => window,
        None => build(app).map_err(say)?,
    };
    // A box that is already on the screen stays where it is.
    if !window.is_visible().unwrap_or(false)
        && let Some(area) = screen(app)
    {
        let (x, y, width) = place(area);
        let height = window
            .inner_size()
            .ok()
            .zip(window.scale_factor().ok())
            .map_or(FIRST_HEIGHT, |(size, scale)| f64::from(size.height) / scale);
        // The position first: it may change the scale the size is read with.
        let _ = window.set_position(PhysicalPosition::new(x, y));
        let _ = window.set_size(LogicalSize::new(width, fit(height, Some(area))));
    }
    window.show().map_err(say)?;
    window.set_focus().map_err(say)?;
    let _ = window.emit_to(LABEL, SHOWN, ());
    Ok(())
}

fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<WebviewWindow<R>> {
    let mut builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(PAGE.into()))
        .title("Quick ask")
        .inner_size(WIDTH, FIRST_HEIGHT)
        .decorations(false)
        .shadow(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .disable_drag_drop_handler()
        // The same strict policy for any worker as the main window (worker_csp.rs).
        .on_web_resource_request(crate::worker_csp::apply);
    // The WebView's profile must be the main window's, as for the pop-out Monitor.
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
    builder.build()
}

/// Hides the box; a reply it waits for goes on.
pub fn hide<R: Runtime>(app: &AppHandle<R>) {
    overlay(app, false);
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
}

/// Removes the box's window: quick ask was turned off, or the app is closing.
pub fn close<R: Runtime>(app: &AppHandle<R>) {
    overlay(app, false);
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.destroy();
    }
}

/// Sets the box's height to what its content needs, within the screen.
pub fn set_height<R: Runtime>(window: &WebviewWindow<R>, height: f64) -> Result<(), String> {
    let area = window
        .current_monitor()
        .ok()
        .flatten()
        .as_ref()
        .map(area_of);
    let width = area.map_or(WIDTH, |a| place(a).2);
    window
        .set_size(LogicalSize::new(width, fit(height, area)))
        .map_err(|e| format!("The quick ask box could not change its size: {e}"))
}

/// While the box has the focus over a game, the game is still there: Game mode must not take the
/// missing full-screen window for its end and load a model.
fn overlay<R: Runtime>(app: &AppHandle<R>, on: bool) {
    if let Some(game) = app.try_state::<Arc<GameMode>>() {
        game.set_overlay(on);
    }
}

/// Window events that concern the box (called from `main.rs` for every window).
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    let app = window.app_handle();
    match (window.label(), event) {
        (LABEL, WindowEvent::Focused(true)) => overlay(app, true),
        (LABEL, WindowEvent::Focused(false)) => {
            overlay(app, false);
            leave(app);
        }
        // Alt+F4 in the box hides it like Esc, so the next press is still instant.
        (LABEL, WindowEvent::CloseRequested { api, .. }) => {
            api.prevent_close();
            hide(app);
        }
        ("main", WindowEvent::Destroyed) => close(app),
        _ => {}
    }
}

/// The box lost the focus: hidden a moment later, unless it got it back or a reply is running.
fn leave<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(SETTLE);
        let away = app
            .get_webview_window(LABEL)
            .is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_focused().unwrap_or(true));
        if away && may_hide(&app) {
            hide(&app);
        }
    });
}

fn may_hide<R: Runtime>(app: &AppHandle<R>) -> bool {
    let (Some(waiting), Some(chats)) = (app.try_state::<QuickBox>(), app.try_state::<ChatState>())
    else {
        return true;
    };
    let chats = chats.service();
    waiting.may_hide(|chat| chats.is_busy(chat))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area {
        x: 0,
        y: 0,
        width: 1920,
        height: 1040,
        scale: 1.0,
    };

    #[test]
    fn the_box_opens_near_the_top_centre_of_the_screen() {
        assert_eq!(place(SCREEN), (640, 166, 640.0));
        // A second screen to the left, at 150 %.
        let left = Area {
            x: -2560,
            y: 100,
            width: 2560,
            height: 1400,
            scale: 1.5,
        };
        assert_eq!(place(left), (-2560 + 800, 100 + 224, 640.0));
        // A narrow screen: a margin each side.
        let narrow = Area {
            width: 500,
            ..SCREEN
        };
        assert_eq!(place(narrow), (16, 166, 468.0));
    }

    #[test]
    fn its_height_follows_the_content_within_the_screen() {
        assert_eq!(fit(300.0, Some(SCREEN)), 300.0);
        assert_eq!(fit(5.0, Some(SCREEN)), 96.0);
        assert!((fit(9000.0, Some(SCREEN)) - 1040.0 * MOST).abs() < 0.01);
        assert_eq!(fit(f64::NAN, Some(SCREEN)), FIRST_HEIGHT);
        assert_eq!(fit(9000.0, None), 560.0);
    }

    #[test]
    fn it_stays_open_while_a_reply_is_running() {
        let waiting = QuickBox::default();
        assert!(waiting.may_hide(|_| true), "nothing asked yet");
        waiting.sending();
        assert!(!waiting.may_hide(|_| false));
        waiting.replying("chat-1");
        assert!(!waiting.may_hide(|chat| chat == "chat-1"));
        assert!(waiting.may_hide(|_| false), "the reply is saved");
        waiting.done();
        assert!(waiting.may_hide(|_| true));
    }
}
