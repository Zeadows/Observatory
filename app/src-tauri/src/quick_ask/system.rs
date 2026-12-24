//! The system's global shortcuts, through the official global-shortcut plugin. Kept thin: it
//! can only be tried on a real desktop.

use super::{Refusal, Registrar, shortcut::Shortcut, window};
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_global_shortcut::{GlobalShortcut, GlobalShortcutExt, ShortcutState};

/// Registers through the plugin, which is added to the app the first time a shortcut is needed.
pub struct System(pub AppHandle<Wry>);

/// The plugin's text for a combination that something else holds (`global_hotkey::Error`).
const TAKEN: &str = "already registered";

const WAYLAND: &str = "This desktop uses Wayland, which doesn't let an app register a shortcut that works everywhere. Open quick ask from the tray menu or the command palette instead. On an X11 session the shortcut works.";

/// Wayland has no global shortcuts for ordinary apps. An app running through XWayland can ask
/// for one, but it then works only while another X11 window has the keyboard, so none is offered.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn wayland(session: Option<&str>, wayland_display: bool, x11_display: bool) -> bool {
    session == Some("wayland") || wayland_display || !x11_display
}

impl System {
    /// The plugin's manager has to be made on the main thread, whose messages it listens to.
    fn plugin(&self) -> Result<(), String> {
        if self.0.try_state::<GlobalShortcut<Wry>>().is_some() {
            return Ok(());
        }
        let app = self.0.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.0
            .run_on_main_thread(move || {
                let added = app.plugin(tauri_plugin_global_shortcut::Builder::new().build());
                let _ = tx.send(added.map_err(|e| e.to_string()));
            })
            .map_err(|e| e.to_string())?;
        rx.recv().map_err(|e| e.to_string())?
    }
}

/// Both calls wait for the main thread, so they must come from another one.
impl Registrar for System {
    fn unsupported(&self) -> Option<&'static str> {
        #[cfg(target_os = "linux")]
        {
            let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
            let session = std::env::var("XDG_SESSION_TYPE").ok();
            wayland(session.as_deref(), set("WAYLAND_DISPLAY"), set("DISPLAY")).then_some(WAYLAND)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = WAYLAND;
            None
        }
    }

    fn register(&self, shortcut: &Shortcut) -> Result<(), Refusal> {
        self.plugin().map_err(Refusal::Other)?;
        self.0
            .global_shortcut()
            .on_shortcut(shortcut.to_string().as_str(), |app, _, event| {
                if event.state == ShortcutState::Pressed {
                    window::toggle(app);
                }
            })
            .map_err(|e| {
                let text = e.to_string();
                if text.contains(TAKEN) {
                    Refusal::Taken
                } else {
                    Refusal::Other(text)
                }
            })
    }

    fn unregister(&self, shortcut: &Shortcut) -> Result<(), String> {
        self.0
            .global_shortcut()
            .unregister(shortcut.to_string().as_str())
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
pub fn readable(name: &str) -> bool {
    name.parse::<tauri_plugin_global_shortcut::Shortcut>()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_is_recognised_however_the_session_says_it() {
        assert!(wayland(Some("wayland"), false, true));
        assert!(wayland(Some("x11"), true, true));
        assert!(wayland(None, false, false), "no X11 to ask");
        assert!(!wayland(Some("x11"), false, true));
        assert!(!wayland(None, false, true));
    }
}
