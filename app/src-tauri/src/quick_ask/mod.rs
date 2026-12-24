//! S18a: quick ask, a small box a global shortcut opens over whatever is on the screen.
//!
//! - **Off until it is turned on.** While it is off no shortcut is registered, the plugin that
//!   registers one is not even added, and the box's window does not exist.
//! - [`shortcut`] decides which combinations are allowed. [`QuickAsk`] keeps the setting and what
//!   is registered in step, through a [`Registrar`] so tests can stand in for the system.
//! - [`window`] owns the box: where it opens, how tall it gets and when it hides.
//! - Questions and answers go through `chat::service::quick`.
//!
//! Design, Linux and Wayland findings, and the manual checklist:
//! `docs/architecture/2026-12-24-quick-ask-and-tray.md`.

pub mod bridge;
pub mod shortcut;
pub mod system;
pub mod window;

use crate::applog;
use crate::chat::service::quick::KEY;
use observatory_chats::{JsonObject, JsonValue, Settings, SettingsStore};
use serde_json::{Value, json};
use shortcut::Shortcut;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Why the system did not register a shortcut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Another program (or the desktop) holds it.
    Taken,
    Other(String),
}

/// The system's global shortcuts.
pub trait Registrar: Send + Sync {
    /// Why global shortcuts can't work here at all.
    fn unsupported(&self) -> Option<&'static str> {
        None
    }
    fn register(&self, shortcut: &Shortcut) -> Result<(), Refusal>;
    fn unregister(&self, shortcut: &Shortcut) -> Result<(), String>;
}

/// The saved choices. A shortcut that is not allowed (a hand-edited file) counts as the default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub on: bool,
    /// `None`: no shortcut, the box opens from the tray, the menu or the command palette.
    pub shortcut: Option<Shortcut>,
}

fn default_shortcut() -> Shortcut {
    Shortcut::parse(shortcut::DEFAULT).expect("the default shortcut is allowed")
}

pub fn prefs(settings: &Settings) -> Prefs {
    let saved = settings.get(KEY).and_then(JsonValue::as_object);
    let field = |key: &str| saved.and_then(|o| o.get(key));
    let shortcut = match field("shortcut") {
        Some(JsonValue::String(text)) if text.is_empty() => None,
        Some(JsonValue::String(text)) => {
            Some(Shortcut::parse(text).unwrap_or_else(|_| default_shortcut()))
        }
        _ => Some(default_shortcut()),
    };
    Prefs {
        on: field("on").and_then(JsonValue::as_bool) == Some(true),
        shortcut,
    }
}

#[derive(Default)]
struct Live {
    registered: Option<Shortcut>,
    /// Why the saved shortcut is not registered though quick ask is on.
    problem: Option<String>,
}

/// Managed state: the setting and the registered shortcut.
pub struct QuickAsk {
    store: Arc<SettingsStore>,
    registrar: Box<dyn Registrar>,
    live: Mutex<Live>,
}

fn refused(shortcut: &Shortcut, refusal: &Refusal) -> String {
    match refusal {
        Refusal::Taken => format!(
            "Another program already uses {shortcut}. Choose another shortcut, or close that program and try again."
        ),
        Refusal::Other(why) => {
            applog::info(&format!("quick ask: could not register {shortcut}: {why}"));
            format!("The system did not accept {shortcut}. Choose another shortcut, or try again.")
        }
    }
}

impl QuickAsk {
    pub fn new(store: Arc<SettingsStore>, registrar: Box<dyn Registrar>) -> Self {
        Self {
            store,
            registrar,
            live: Mutex::default(),
        }
    }

    fn live(&self) -> MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn prefs(&self) -> Result<Prefs, String> {
        self.store
            .get()
            .map(|s| prefs(&s))
            .map_err(|e| e.to_string())
    }

    /// Whether quick ask is on. An unreadable settings file counts as off.
    pub fn is_on(&self) -> bool {
        self.prefs().is_ok_and(|p| p.on)
    }

    /// The registered shortcut's text, for the tray menu and the box.
    pub fn registered(&self) -> Option<String> {
        self.live().registered.as_ref().map(ToString::to_string)
    }

    /// At start: registers the shortcut if quick ask is on. A shortcut another program took
    /// meanwhile leaves the setting alone; the page says so.
    pub fn start(&self) {
        let mut live = self.live();
        if let Ok(prefs) = self.prefs()
            && prefs.on
        {
            self.apply(&mut live, prefs.shortcut.as_ref());
        }
    }

    /// Makes `wanted` the registered shortcut, noting the problem when it can't be.
    fn apply(&self, live: &mut Live, wanted: Option<&Shortcut>) {
        live.problem = None;
        if live.registered.as_ref() == wanted {
            return;
        }
        self.release(live);
        if let Some(wanted) = wanted
            && self.registrar.unsupported().is_none()
        {
            match self.registrar.register(wanted) {
                Ok(()) => live.registered = Some(wanted.clone()),
                Err(refusal) => live.problem = Some(refused(wanted, &refusal)),
            }
        }
    }

    fn release(&self, live: &mut Live) {
        if let Some(old) = live.registered.take()
            && let Err(e) = self.registrar.unregister(&old)
        {
            applog::info(&format!("quick ask: could not release {old}: {e}"));
        }
    }

    /// Turns quick ask on or off. Turning it on again while the shortcut is not registered tries
    /// once more. It stays on when the shortcut is taken: the box still opens from the menus.
    pub fn set_on(&self, on: bool) -> Result<(), String> {
        let mut live = self.live();
        self.save("on", on)?;
        if on {
            self.apply(&mut live, self.prefs()?.shortcut.as_ref());
        } else {
            live.problem = None;
            self.release(&mut live);
        }
        Ok(())
    }

    /// Changes the shortcut; an empty text means none. When the new one can't be registered
    /// nothing changes: the old one stays registered and saved.
    pub fn set_shortcut(&self, text: &str) -> Result<(), String> {
        let wanted = match text.trim() {
            "" => None,
            text => Some(Shortcut::parse(text)?),
        };
        let mut live = self.live();
        let on = self.prefs()?.on && self.registrar.unsupported().is_none();
        let fresh = wanted
            .as_ref()
            .filter(|w| on && live.registered.as_ref() != Some(*w));
        if let Some(new) = fresh {
            self.registrar
                .register(new)
                .map_err(|refusal| refused(new, &refusal))?;
        }
        let saved = self.save(
            "shortcut",
            wanted.as_ref().map(ToString::to_string).unwrap_or_default(),
        );
        if let Err(e) = saved {
            if let Some(new) = fresh {
                let _ = self.registrar.unregister(new);
            }
            return Err(e);
        }
        live.problem = None;
        if on && live.registered != wanted {
            self.release(&mut live);
            live.registered = wanted;
        }
        Ok(())
    }

    fn save(&self, key: &str, value: impl Into<JsonValue>) -> Result<(), String> {
        let value = value.into();
        self.store
            .update(|s| {
                let mut all: JsonObject = s
                    .get(KEY)
                    .and_then(JsonValue::as_object)
                    .cloned()
                    .unwrap_or_default();
                all.insert(key, value);
                s.set(KEY, all);
            })
            .map(|_| ())
            .map_err(|e| format!("Couldn't save the quick ask setting. {e}"))
    }

    /// For Settings: `{ on, shortcut, defaultShortcut, registered, problem, unsupported, note }`.
    /// `shortcut` is `""` for none.
    pub fn status(&self) -> Result<Value, String> {
        let live = self.live();
        let prefs = self.prefs()?;
        let note = prefs
            .shortcut
            .as_ref()
            .filter(|s| s.may_type_characters())
            .map(|s| {
                format!("On some keyboards {s} types a character (Ctrl+Alt is the same as AltGr). If yours does, choose another.")
            });
        Ok(json!({
            "on": prefs.on,
            "shortcut": prefs.shortcut.as_ref().map(ToString::to_string).unwrap_or_default(),
            "defaultShortcut": shortcut::DEFAULT,
            "registered": live.registered.is_some(),
            "problem": live.problem,
            "unsupported": self.registrar.unsupported(),
            "note": note,
        }))
    }
}

#[cfg(test)]
mod tests;
