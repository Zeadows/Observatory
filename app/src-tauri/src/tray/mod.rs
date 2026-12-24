//! S18a: "Keep running in the tray when I close the window", off by default.
//!
//! While it is on, a tray icon is there and closing the main window hides it, so replies, the
//! quick ask shortcut and Local AI go on. While it is off there is no icon and closing the window
//! ends Observatory, as always. Quit (in the tray, the File menu or the command palette) really
//! ends it: the main window is closed for good, which runs the same shutdown as ever
//! (`orderly_shutdown` in `main.rs`).
//!
//! This file holds the decisions, tested without a desktop. [`bridge`] is the thin layer over
//! the real icon, menu and window. Background jobs (a later stage) get their own entries in
//! [`entries`] and nothing else has to change here.
//!
//! Design and manual checklist: `docs/architecture/2026-12-24-quick-ask-and-tray.md`.

pub mod bridge;

use crate::local_ai::service::gb;
use observatory_chats::{JsonObject, JsonValue, Settings, SettingsStore};
use observatory_ollama::LoadedModel;

/// The settings key: `{ keepRunning, told }`.
pub const KEY: &str = "tray";
const KEEP: &str = "keepRunning";
const TOLD: &str = "told";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Prefs {
    pub keep_running: bool,
    /// The first-close explanation has been answered.
    pub told: bool,
}

pub fn prefs(settings: &Settings) -> Prefs {
    let on = |key: &str| {
        settings
            .get(KEY)
            .and_then(JsonValue::as_object)
            .and_then(|o| o.get(key))
            .and_then(JsonValue::as_bool)
            == Some(true)
    };
    Prefs {
        keep_running: on(KEEP),
        told: on(TOLD),
    }
}

fn save(store: &SettingsStore, change: impl FnOnce(&mut JsonObject)) -> Result<(), String> {
    store
        .update(|s| {
            let mut all = s
                .get(KEY)
                .and_then(JsonValue::as_object)
                .cloned()
                .unwrap_or_default();
            change(&mut all);
            s.set(KEY, all);
        })
        .map(|_| ())
        .map_err(|e| format!("Couldn't save the tray setting. {e}"))
}

/// Turning it off also forgets that it was explained, so turning it on again explains it again.
pub fn save_keep_running(store: &SettingsStore, on: bool) -> Result<(), String> {
    save(store, |all| {
        all.insert(KEEP, on);
        if !on {
            all.remove(TOLD);
        }
    })
}

pub fn save_told(store: &SettingsStore) -> Result<(), String> {
    save(store, |all| {
        all.insert(TOLD, true);
    })
}

/// What closing the main window does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closing {
    /// What it always did: asks about unsaved text, then ends Observatory.
    Ends,
    /// Stays open while the page says where the window is about to go.
    Explains,
    /// Hides the window. Its page keeps running, so unsaved text is still there.
    Hides,
}

/// `icon`: a tray icon is really there; without one a hidden window could not be found again.
/// `explaining`: the page was already asked to explain and has not answered, so a page that is
/// broken cannot keep the window from closing.
pub fn closing(prefs: Prefs, icon: bool, explaining: bool) -> Closing {
    if !prefs.keep_running || !icon {
        Closing::Ends
    } else if prefs.told || explaining {
        Closing::Hides
    } else {
        Closing::Explains
    }
}

/// The menu's items by what they do; the ids are also the ids of the menu events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Open,
    QuickAsk,
    Status,
    GameMode,
    Quit,
}

impl Item {
    pub fn id(self) -> &'static str {
        match self {
            Self::Open => "tray-open",
            Self::QuickAsk => "tray-quick-ask",
            Self::Status => "tray-status",
            Self::GameMode => "tray-game-mode",
            Self::Quit => "tray-quit",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        [
            Self::Open,
            Self::QuickAsk,
            Self::Status,
            Self::GameMode,
            Self::Quit,
        ]
        .into_iter()
        .find(|item| item.id() == id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Line,
    Item {
        item: Item,
        text: String,
        enabled: bool,
        /// `Some` for an item with a tick.
        ticked: Option<bool>,
    },
}

/// What the menu shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub quick_ask: bool,
    pub shortcut: Option<String>,
    pub status: String,
    /// `None` where Game mode can't work (it watches Windows only).
    pub game_mode: Option<bool>,
}

/// The menu, top to bottom.
pub fn entries(view: &View) -> Vec<Entry> {
    let item = |item, text: &str, enabled| Entry::Item {
        item,
        text: text.to_owned(),
        enabled,
        ticked: None,
    };
    let quick = match (&view.shortcut, view.quick_ask) {
        (_, false) => "Quick ask (off in Settings)".to_owned(),
        (Some(keys), true) => format!("Quick ask ({keys})"),
        (None, true) => "Quick ask".to_owned(),
    };
    let mut all = vec![
        item(Item::Open, "Open Observatory", true),
        item(Item::QuickAsk, &quick, view.quick_ask),
        Entry::Line,
        // On Linux the icon reports no pointer, so choosing the line is what refreshes it.
        item(Item::Status, &view.status, cfg!(target_os = "linux")),
    ];
    if let Some(on) = view.game_mode {
        all.push(Entry::Item {
            item: Item::GameMode,
            text: "Game mode".to_owned(),
            enabled: true,
            ticked: Some(on),
        });
    }
    all.push(Entry::Line);
    all.push(item(Item::Quit, "Quit Observatory", true));
    all
}

/// Shown until something has been asked.
pub const NOT_ASKED: &str = "Show what is loaded";

/// One line on what is loaded. `loaded` is Ollama's own list (`None`: it doesn't answer), which
/// says how much graphics memory each model takes. `gpu` is the Monitor's last reading, used and
/// total bytes, and only when it is fresh: with the window hidden the Monitor rests.
pub fn status_line(loaded: Option<&[LoadedModel]>, gpu: Option<(u64, u64)>) -> String {
    let Some(loaded) = loaded else {
        return "Local AI is off".to_owned();
    };
    let what = match loaded {
        [] => "No model loaded".to_owned(),
        [one] => format!("{} loaded", short(&one.name)),
        more => format!("{} models loaded", more.len()),
    };
    let own: u64 = loaded.iter().filter_map(|m| m.size_vram).sum();
    match gpu {
        Some((used, total)) => {
            format!("{what} · {} of {} graphics memory", gb(used), gb(total))
        }
        None if own > 0 => format!("{what} · {} graphics memory", gb(own)),
        None => what,
    }
}

/// A menu gets as wide as its longest item, and `&` marks a key there.
fn short(name: &str) -> String {
    let short: String = if name.chars().count() <= 40 {
        name.to_owned()
    } else {
        name.chars().take(39).chain(['…']).collect()
    };
    short.replace('&', "&&")
}

#[cfg(test)]
mod tests;
