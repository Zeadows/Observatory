//! The real tray icon, its menu and the main window (see the module docs in `mod.rs`), and the
//! page's commands. Kept thin: a tray can only be tried on a real desktop.

use super::{Closing, Entry, Item, NOT_ASKED, View, closing, entries, prefs, status_line};
use crate::applog;
use crate::close_guard::CloseGuard;
use crate::game_mode;
use crate::quick_ask::{self, QuickAsk};
use crate::telemetry::bridge::TelemetryBridge;
use observatory_chats::SettingsStore;
use observatory_ollama::OllamaClient;
// No code in it: it switches on `tauri/tray-icon`.
use observatory_tray_icon as _;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Runtime, State, Window, WindowEvent, Wry};

const ID: &str = "observatory";
const MAIN: &str = "main";
/// Asks the page to say where the window goes, the first time it is closed to the tray.
pub const EXPLAIN: &str = "tray-explain";
/// Tells the page a setting it shows was changed outside it (Game mode, in the tray menu).
pub const SETTINGS_CHANGED: &str = "settings-changed";
/// Hovering the icon asks what is loaded, at most this often.
const EVERY: Duration = Duration::from_secs(2);
/// A Monitor reading older than this is not shown as the present.
const FRESH: Duration = Duration::from_secs(5);

#[cfg(target_os = "linux")]
const NO_TRAY: &str =
    "This desktop shows no tray icons, so closing the window still ends Observatory.";
#[cfg(target_os = "linux")]
const NO_LIBRARY: &str = "Tray icons need the system library libayatana-appindicator3, which isn't installed or can't be used here, so closing the window still ends Observatory.";
const FAILED: &str = "The tray icon could not be made, so closing the window still ends Observatory. The log file has the details.";
/// The icon was made, but the system doesn't have it (tray-icon only waits for the taskbar then).
const NOT_THERE: &str = "The system isn't showing Observatory's tray icon, so closing the window ends Observatory. Try again makes the icon once more.";
const TOOLTIP: &str = "Observatory";
const STARTING: &str = "Observatory is still starting. Try again in a moment.";
const TASK: &str = "The tray setting failed";

/// The items whose text or tick changes.
struct Live<R: Runtime> {
    quick: MenuItem<R>,
    status: MenuItem<R>,
    game: Option<CheckMenuItem<R>>,
}

/// Whether the system really has the icon. On Windows tray-icon reports success when the taskbar
/// refused it, so it is asked to take the tooltip again: `Shell_NotifyIcon(NIM_MODIFY)` fails for
/// an icon the taskbar doesn't have, and works for one in the closed overflow area too, where
/// the icon's rectangle may not be known. On Linux this always works; [`missing`] looks there.
fn is_there<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.tray_by_id(ID)
        .is_some_and(|icon| icon.set_tooltip(Some(TOOLTIP)).is_ok())
}

/// Managed state.
pub struct Tray<R: Runtime> {
    store: Arc<SettingsStore>,
    client: OllamaClient,
    /// The icon's changing items while it is there.
    live: Mutex<Option<Live<R>>>,
    /// Held while the icon is made or removed.
    applying: Mutex<()>,
    /// Why there is no icon though one was wanted.
    problem: Mutex<Option<&'static str>>,
    explaining: AtomicBool,
    /// Menu events have one listener for the app's whole life.
    listening: AtomicBool,
    asked: Mutex<Option<Instant>>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<R: Runtime> Tray<R> {
    pub fn new(store: Arc<SettingsStore>, client: OllamaClient) -> Self {
        Self {
            store,
            client: client.with_timeout(Duration::from_secs(2)),
            live: Mutex::new(None),
            applying: Mutex::new(()),
            problem: Mutex::new(None),
            explaining: AtomicBool::new(false),
            listening: AtomicBool::new(false),
            asked: Mutex::new(None),
        }
    }

    fn prefs(&self) -> super::Prefs {
        self.store.get().map(|s| prefs(&s)).unwrap_or_default()
    }

    fn has_icon(&self) -> bool {
        lock(&self.live).is_some()
    }

    /// `{ keepRunning, shown, problem }`. `there`: see [`is_there`].
    fn status(&self, there: bool) -> Value {
        let made = self.has_icon();
        json!({
            "keepRunning": self.prefs().keep_running,
            "shown": made && there,
            "problem": lock(&self.problem).or((made && !there).then_some(NOT_THERE)),
        })
    }
}

fn state<R: Runtime>(app: &AppHandle<R>) -> Option<State<'_, Tray<R>>> {
    app.try_state::<Tray<R>>()
}

/// Why this desktop can't show a tray icon now, if it can't.
#[cfg(not(target_os = "linux"))]
fn missing() -> Option<&'static str> {
    None
}

/// On Linux the icon goes through a library that is loaded when it is first used, and ends the
/// program when it is missing, so it is looked for first. Then the desktop must be showing icons
/// at all: plain GNOME does not.
#[cfg(target_os = "linux")]
fn missing() -> Option<&'static str> {
    use gtk::prelude::*;
    use gtk::{gio, glib};
    let library = [c"libayatana-appindicator3.so.1", c"libappindicator3.so.1"]
        .into_iter()
        // SAFETY: a constant, NUL-terminated name. The library stays loaded, as the tray needs it.
        .any(|name| !unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_LAZY) }.is_null());
    if !library {
        return Some(NO_LIBRARY);
    }
    let asked = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).and_then(|bus| {
        bus.call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            Some(&("org.kde.StatusNotifierWatcher",).to_variant()),
            glib::VariantTy::new("(b)").ok(),
            gio::DBusCallFlags::NONE,
            500,
            gio::Cancellable::NONE,
        )
    });
    let shown = asked.is_ok_and(|reply| reply.child_value(0).get::<bool>() == Some(true));
    (!shown).then_some(NO_TRAY)
}

/// Shows or removes the icon to match the setting. Not for the main thread, which it waits for.
pub fn apply<R: Runtime>(app: &AppHandle<R>) {
    let Some(tray) = state(app) else { return };
    let _applying = lock(&tray.applying);
    *lock(&tray.problem) = None;
    if !tray.prefs().keep_running {
        remove(app);
        return;
    }
    if tray.has_icon() {
        if is_there(app) {
            return;
        }
        remove(app);
    }
    let view = view(app, &tray, NOT_ASKED.to_owned());
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = app.clone();
    let asked = app.run_on_main_thread(move || {
        let made = match missing() {
            Some(why) => Err(why),
            None => build(&handle, &view).map_err(|e| {
                applog::info(&format!("tray: could not make the icon ({e})"));
                FAILED
            }),
        };
        let _ = tx.send(made);
    });
    let problem = match asked.map(|()| rx.recv()) {
        Ok(Ok(Ok(live))) => {
            *lock(&tray.live) = Some(live);
            // Kept all the same: it appears once the taskbar is ready.
            if !is_there(app) {
                applog::info("tray: the system did not take the icon");
            }
            return;
        }
        Ok(Ok(Err(why))) => why,
        Ok(Err(_)) | Err(_) => FAILED,
    };
    *lock(&tray.problem) = Some(problem);
}

/// Takes the icon away, if it is there.
pub fn remove<R: Runtime>(app: &AppHandle<R>) {
    if let Some(tray) = state(app)
        && lock(&tray.live).take().is_some()
    {
        let _ = app.remove_tray_by_id(ID);
    }
}

fn build<R: Runtime>(app: &AppHandle<R>, view: &View) -> tauri::Result<Live<R>> {
    let (mut quick, mut status, mut game) = (None, None, None);
    let mut items: Vec<Box<dyn IsMenuItem<R>>> = Vec::new();
    for entry in entries(view) {
        let Entry::Item {
            item,
            text,
            enabled,
            ticked,
        } = entry
        else {
            items.push(Box::new(PredefinedMenuItem::separator(app)?));
            continue;
        };
        if let Some(ticked) = ticked {
            let made = CheckMenuItem::with_id(app, item.id(), text, enabled, ticked, None::<&str>)?;
            game = Some(made.clone());
            items.push(Box::new(made));
            continue;
        }
        let made = MenuItem::with_id(app, item.id(), text, enabled, None::<&str>)?;
        match item {
            Item::QuickAsk => quick = Some(made.clone()),
            Item::Status => status = Some(made.clone()),
            _ => {}
        }
        items.push(Box::new(made));
    }
    let items: Vec<&dyn IsMenuItem<R>> = items.iter().map(AsRef::as_ref).collect();
    let menu = Menu::with_items(app, &items)?;
    let mut builder = TrayIconBuilder::with_id(ID)
        .menu(&menu)
        .tooltip(TOOLTIP)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|icon, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } => show_main(icon.app_handle()),
            // The menu opens with a right click, so what it says is asked for on the way there.
            TrayIconEvent::Enter { .. } => refresh_soon(icon.app_handle()),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    if state(app).is_some_and(|tray| !tray.listening.swap(true, Ordering::SeqCst)) {
        app.on_menu_event(|app, event| {
            if let Some(item) = Item::from_id(event.id().as_ref()) {
                chosen(app, item);
            }
        });
    }
    builder.build(app)?;
    let lost = || tauri::Error::from(std::io::Error::other("a menu item is missing"));
    Ok(Live {
        quick: quick.ok_or_else(lost)?,
        status: status.ok_or_else(lost)?,
        game,
    })
}

/// What the menu says now. Not for the main thread: it can wait for a shortcut's registration.
fn view<R: Runtime>(app: &AppHandle<R>, tray: &Tray<R>, status: String) -> View {
    let quick = app.try_state::<QuickAsk>();
    View {
        quick_ask: quick.as_ref().is_some_and(|q| q.is_on()),
        shortcut: quick.and_then(|q| q.registered()),
        status,
        // Game mode watches Windows only (`game_mode::platform`).
        game_mode: cfg!(windows).then(|| {
            tray.store
                .get()
                .is_ok_and(|s| game_mode::enabled(&s, game_mode::ENABLED))
        }),
    }
}

/// [`refresh`] on its own thread, at most every [`EVERY`].
fn refresh_soon<R: Runtime>(app: &AppHandle<R>) {
    let Some(tray) = state(app) else { return };
    {
        let mut asked = lock(&tray.asked);
        if asked.is_some_and(|at| at.elapsed() < EVERY) {
            return;
        }
        *asked = Some(Instant::now());
    }
    let app = app.clone();
    std::thread::spawn(move || refresh(&app));
}

/// Asks Ollama once what is loaded and puts it, and the current settings, in the menu.
/// Nothing repeats this: it runs when someone is about to look.
pub fn refresh<R: Runtime>(app: &AppHandle<R>) {
    let Some(tray) = state(app).filter(|t| t.has_icon()) else {
        return;
    };
    let loaded = tray.client.loaded_models().ok();
    let gpu = app.try_state::<TelemetryBridge>().and_then(|bridge| {
        let now = bridge.snapshot_reader().snapshot();
        let gpu = now
            .gpu
            .filter(|_| now.sampled_at.is_some_and(|at| at.elapsed() < FRESH))?;
        Some((gpu.memory_used_bytes?, gpu.memory_total_bytes?))
    });
    let view = view(app, &tray, status_line(loaded.as_deref(), gpu));
    // Copied out first: changing an item waits for the main thread, which may want the lock.
    let items = lock(&tray.live)
        .as_ref()
        .map(|l| (l.quick.clone(), l.status.clone(), l.game.clone()));
    let Some((quick, status, game)) = items else {
        return;
    };
    for entry in entries(&view) {
        let Entry::Item {
            item,
            text,
            enabled,
            ticked,
        } = entry
        else {
            continue;
        };
        let _ = match (item, &game) {
            (Item::QuickAsk, _) => quick
                .set_text(text)
                .and_then(|()| quick.set_enabled(enabled)),
            (Item::Status, _) => status.set_text(text),
            (Item::GameMode, Some(game)) => game.set_checked(ticked == Some(true)),
            _ => Ok(()),
        };
    }
}

/// Runs on the main thread, so whatever may wait goes to its own.
fn chosen<R: Runtime>(app: &AppHandle<R>, item: Item) {
    let work: fn(&AppHandle<R>) = match item {
        Item::Open => return show_main(app),
        Item::Quit => return quit(app),
        Item::QuickAsk => |app| {
            let _ = quick_ask::window::open(app);
        },
        Item::Status => refresh,
        Item::GameMode => switch_game_mode,
    };
    let app = app.clone();
    std::thread::spawn(move || work(&app));
}

fn switch_game_mode<R: Runtime>(app: &AppHandle<R>) {
    let Some(tray) = state(app) else { return };
    let saved = tray.store.update(|s| {
        let on = game_mode::enabled(s, game_mode::ENABLED);
        s.set(game_mode::ENABLED, !on);
    });
    match saved {
        Ok(_) => {
            let _ = app.emit_to(MAIN, SETTINGS_CHANGED, ());
        }
        Err(e) => applog::info(&format!("tray: could not change Game mode: {e}")),
    }
    refresh(app);
}

/// Brings the main window back, wherever it was.
pub fn show_main<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window(MAIN) else {
        return;
    };
    let failed = crate::lifecycle::instance::bring_to_front(&window);
    if !failed.is_empty() {
        applog::info(&format!(
            "tray: could not bring the window forward ({})",
            failed.join("; ")
        ));
    }
    crate::lifecycle::window_visibility_changed(&window.as_ref().window(), false);
}

fn hide_main<R: Runtime>(window: &Window<R>) {
    if let Err(e) = window.hide() {
        applog::info(&format!("tray: could not hide the window: {e}"));
        return;
    }
    applog::info("tray: the window was closed to the tray");
    crate::lifecycle::window_visibility_changed(window, false);
    refresh_soon(window.app_handle());
}

/// Ends Observatory, whatever the setting says. Unsaved text is asked about first, with the
/// window in front.
pub fn quit<R: Runtime>(app: &AppHandle<R>) {
    if app.state::<CloseGuard>().hold() {
        show_main(app);
        let _ = app.emit_to(MAIN, crate::close_guard::EVENT, json!({ "quit": true }));
    } else {
        end(app);
    }
}

/// Closes the main window for good. Everything else follows from that as it always has: the
/// other windows close, the app exits and `orderly_shutdown` runs.
pub fn end<R: Runtime>(app: &AppHandle<R>) {
    if app
        .get_webview_window(MAIN)
        .is_none_or(|window| window.destroy().is_err())
    {
        app.exit(0);
    }
}

/// Whether a hidden window could be found again, asked at the moment it would be hidden.
fn can_hide<R: Runtime>(app: &AppHandle<R>, tray: &Tray<R>) -> bool {
    let icon = tray.has_icon() && missing().is_none() && is_there(app);
    if !icon {
        applog::info("tray: there is no icon, so the window is not hidden");
    }
    icon
}

/// A close of the main window (its button, Alt+F4, the taskbar). True when it was dealt with
/// here, so the usual close must not go on.
pub fn on_close<R: Runtime>(window: &Window<R>) -> bool {
    let app = window.app_handle();
    let Some(tray) = state(app).filter(|_| window.label() == MAIN) else {
        return false;
    };
    let prefs = tray.prefs();
    let icon = prefs.keep_running && can_hide(app, &tray);
    match closing(prefs, icon, tray.explaining.load(Ordering::SeqCst)) {
        Closing::Ends => false,
        Closing::Explains => {
            tray.explaining.store(true, Ordering::SeqCst);
            // A close from the taskbar can come while the window is minimised.
            let _ = window.unminimize();
            let _ = window.set_focus();
            let _ = window.emit_to(MAIN, EXPLAIN, ());
            true
        }
        Closing::Hides => {
            tray.explaining.store(false, Ordering::SeqCst);
            hide_main(window);
            true
        }
    }
}

#[cfg(test)]
#[path = "close_tests.rs"]
mod close_tests;

/// The icon goes with the main window, so none is left behind in the tray.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if window.label() == MAIN && matches!(event, WindowEvent::Destroyed) {
        remove(window.app_handle());
    }
}

/// `{ keepRunning, shown, problem }`: the setting, whether the icon is there, and why not.
#[tauri::command]
pub async fn tray_status(app: AppHandle) -> Result<Value, String> {
    Ok(app
        .try_state::<Tray<Wry>>()
        .ok_or(STARTING)?
        .status(is_there(&app)))
}

/// Turns "Keep running in the tray when I close the window" on or off; on again tries a missing
/// icon once more. Returns the status.
#[tauri::command]
pub async fn tray_set(app: AppHandle, on: bool) -> Result<Value, String> {
    crate::bridge_util::blocking("tray_set", TASK, move || {
        let tray = state(&app).ok_or(STARTING)?;
        super::save_keep_running(&tray.store, on)?;
        apply(&app);
        Ok(tray.status(is_there(&app)))
    })
    .await
}

/// The answer to the first-close explanation: `hide` (and don't explain again), `quit`, or
/// `stay` to leave the window open.
#[tauri::command]
pub async fn tray_first_close(app: AppHandle, answer: String) -> Result<(), String> {
    let tray = state(&app).ok_or(STARTING)?;
    tray.explaining.store(false, Ordering::SeqCst);
    match answer.as_str() {
        "stay" => {}
        "quit" => quit(&app),
        "hide" => {
            // It may have gone while the question was open.
            if !can_hide(&app, &tray) {
                return Err(NOT_THERE.to_owned());
            }
            if let Err(e) = super::save_told(&tray.store) {
                applog::info(&e);
            }
            if let Some(window) = app.get_webview_window(MAIN) {
                hide_main(&window.as_ref().window());
            }
        }
        _ => return Err("Choose hide, quit or stay.".to_owned()),
    }
    Ok(())
}

/// File › Quit and the command palette.
#[tauri::command]
pub async fn app_quit(app: AppHandle) -> Result<(), String> {
    quit(&app);
    Ok(())
}
