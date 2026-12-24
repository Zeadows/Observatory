//! Polish C: unsaved text is never lost by closing the window without being asked. The page
//! says when it holds unsaved text; a close of the main window (its button, Alt+F4, the
//! taskbar) is then held back and the page asks: save, discard or keep editing. The page
//! With "Keep running in the tray" on (S18a, `tray/`) a close only hides the window, whose page
//! keeps its text, so nothing is asked then; Quit asks as before. The page
//! answers a held close by arming the guard again, so a page that never answers (broken or
//! reloading) cannot trap the window: the next close goes through.

use std::sync::{Mutex, PoisonError};
use tauri::{AppHandle, Emitter, Manager, Runtime, State, Window, WindowEvent};

/// Sent to the main window when a close was held back (js/leaveguard.js); `{ quit: true }` when
/// Quit was chosen.
pub const EVENT: &str = "close-asked";
const MAIN: &str = "main";

#[derive(Default)]
struct Flags {
    /// The page holds unsaved text.
    unsaved: bool,
    /// A close was held and the page has not answered yet.
    unanswered: bool,
}

#[derive(Default)]
pub struct CloseGuard(Mutex<Flags>);

impl CloseGuard {
    fn flags(&self) -> std::sync::MutexGuard<'_, Flags> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the page says about its text; this also answers a held close.
    pub fn set(&self, unsaved: bool) {
        *self.flags() = Flags {
            unsaved,
            unanswered: false,
        };
    }

    /// A close of the main window was asked for. True: hold it and let the page ask.
    pub fn hold(&self) -> bool {
        let mut flags = self.flags();
        let hold = flags.unsaved && !flags.unanswered;
        flags.unanswered = hold;
        hold
    }
}

/// Holds a close of the main window while there is unsaved text.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    let WindowEvent::CloseRequested { api, .. } = event else {
        return;
    };
    if crate::tray::bridge::on_close(window) {
        api.prevent_close();
        return;
    }
    if window.label() == MAIN && window.state::<CloseGuard>().hold() {
        api.prevent_close();
        // A close from the taskbar can come while the window is minimised: bring it back so
        // the question is seen instead of waiting invisibly.
        let _ = window.unminimize();
        let _ = window.set_focus();
        let _ = window.emit_to(MAIN, EVENT, ());
    }
}

/// The page holds (or no longer holds) unsaved text.
#[tauri::command]
pub fn close_guard_set(guard: State<'_, CloseGuard>, unsaved: bool) {
    guard.set(unsaved);
}

/// Closes the main window once the text was saved or discarded (the page has no close
/// permission of its own on Linux). `quit`: the question came from Quit, which ends Observatory
/// whatever the tray setting says.
#[tauri::command]
pub fn close_guard_close<R: Runtime>(
    app: AppHandle<R>,
    guard: State<'_, CloseGuard>,
    quit: Option<bool>,
) -> Result<(), String> {
    guard.set(false);
    if quit == Some(true) {
        crate::tray::bridge::end(&app);
        return Ok(());
    }
    match app.get_webview_window(MAIN) {
        Some(window) => window
            .close()
            .map_err(|e| format!("Observatory could not close its window: {e}. Close it again.")),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::CloseGuard;

    #[test]
    fn a_close_is_held_only_over_unsaved_text() {
        let guard = CloseGuard::default();
        assert!(!guard.hold(), "nothing was typed");
        guard.set(true);
        assert!(guard.hold());
        guard.set(false);
        assert!(!guard.hold(), "saved or discarded");
    }

    #[test]
    fn a_page_that_answers_keeps_the_window_and_a_silent_one_cannot_trap_it() {
        let guard = CloseGuard::default();
        guard.set(true);
        assert!(guard.hold());
        guard.set(true); // the page heard it and is asking
        assert!(guard.hold(), "a further close is held while the page asks");
        assert!(!guard.hold(), "no answer: the next close goes through");
    }
}
