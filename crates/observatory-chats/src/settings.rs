//! App settings in `<data>/settings.json`, in LOCAL's format (`server/storage/settings.js`,
//! version 1): the same keys, the same defaults and the same cleaning of saved values, written
//! as `JSON.stringify(settings, null, 2)` through a temporary file.
//!
//! Reading follows LOCAL's `get()` exactly: a saved value is used only when it has the same
//! JavaScript `typeof` as the default, then `perModel`, `mode`, `allowedFolders`, `maxLookups`
//! and `skills` are cleaned or fall back. Values are not otherwise checked here (LOCAL does
//! that in its routes, ported in the app's settings service).
//!
//! Two deliberate differences from LOCAL, both about not losing data:
//! - **Unknown top-level keys are kept** in the file (after LOCAL's keys, in their own order)
//!   instead of being dropped on the next save. [`Settings::public_value`] leaves them out, so
//!   the app sees exactly LOCAL's shape.
//! - **A damaged file** (not JSON) reads as the defaults instead of failing every request, and
//!   is moved to `settings.damaged.json` before the next save replaces it.

use crate::error::{ChatError, Result};
use crate::json::{JsonObject, JsonValue};
use crate::store::write_atomic;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// LOCAL's `DEFAULT_MODEL` (`server/config.js`).
pub const DEFAULT_MODEL: &str = "gemma4-e4b-huihui-abliterated-q4_k_s:8k";

/// LOCAL's settings keys, in its order.
pub const SETTINGS_KEYS: [&str; 10] = [
    "version",
    "theme",
    "systemPrompt",
    "showReasoning",
    "model",
    "perModel",
    "mode",
    "allowedFolders",
    "maxLookups",
    "skills",
];

fn skill_defaults() -> JsonObject {
    let mut o = JsonObject::new();
    o.insert("enabled", true);
    o.insert("off", JsonValue::Array(Vec::new()));
    o.insert("offGroups", JsonValue::Array(Vec::new()));
    o
}

/// LOCAL's `defaultSettings()`.
fn defaults() -> JsonObject {
    let mut o = JsonObject::new();
    o.insert("version", 1u64);
    o.insert("theme", "system"); // system | dark | light
    o.insert("systemPrompt", "");
    o.insert("showReasoning", false);
    o.insert("model", DEFAULT_MODEL);
    // { [model]: { think: bool, options: { num_ctx, temperature, ... } } }; only changed values.
    o.insert("perModel", JsonObject::new());
    // Developer mode and skills: stored and cleaned, not used by this app yet.
    o.insert("mode", "chat"); // chat | developer
    o.insert("allowedFolders", JsonValue::Array(Vec::new()));
    o.insert("maxLookups", 10u64);
    o.insert("skills", skill_defaults());
    o
}

/// JavaScript's `typeof` for a JSON value (`null` and arrays are `"object"`).
fn js_typeof(v: &JsonValue) -> &'static str {
    match v {
        JsonValue::Bool(_) => "boolean",
        JsonValue::Number(_) => "number",
        JsonValue::String(_) => "string",
        JsonValue::Null | JsonValue::Array(_) | JsonValue::Object(_) => "object",
    }
}

/// JavaScript's `String.length`: UTF-16 units.
fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// LOCAL's `SKILL_NAME`: `^[a-z0-9][a-z0-9-]{0,39}$`.
fn is_skill_name(s: &str) -> bool {
    let mut bytes = s.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && s.len() <= 40
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// LOCAL's `cleanSkillPrefs`: a fresh `{ enabled, off, offGroups }`.
fn clean_skill_prefs(value: &JsonValue) -> JsonObject {
    let empty = JsonObject::new();
    let v = value.as_object().unwrap_or(&empty);
    let names = |list: Option<&JsonValue>| -> JsonValue {
        let Some(items) = list.and_then(JsonValue::as_array) else {
            return JsonValue::Array(Vec::new());
        };
        let mut seen = HashSet::new();
        JsonValue::Array(
            items
                .iter()
                .filter_map(JsonValue::as_str)
                .filter(|n| is_skill_name(n) && seen.insert(n.to_owned()))
                .take(500)
                .map(JsonValue::from)
                .collect(),
        )
    };
    let mut o = JsonObject::new();
    o.insert("enabled", v.get("enabled") != Some(&JsonValue::Bool(false)));
    o.insert("off", names(v.get("off")));
    o.insert("offGroups", names(v.get("offGroups")));
    o
}

/// A whole number stored as any JSON number (`10` or `10.0`).
fn js_integer(v: &JsonValue) -> Option<f64> {
    v.as_f64().filter(|n| n.fract() == 0.0)
}

/// One model's stored choices, read as LOCAL's `resolveModel` reads them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelPrefs {
    /// `prefs.think === true`: off unless the owner turned it on.
    pub think: bool,
    /// `prefs.options` as stored (not yet filtered; the request builder drops anything unsafe).
    pub options: JsonObject,
}

/// Cleaned settings: LOCAL's keys in LOCAL's order, then any unknown keys.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    fields: JsonObject,
}

impl Default for Settings {
    fn default() -> Self {
        Self { fields: defaults() }
    }
}

impl Settings {
    /// LOCAL's `get()` over a saved value (`{}` when there is none or it is not an object).
    pub fn clean(saved: &JsonValue) -> Self {
        let empty = JsonObject::new();
        let saved = saved.as_object().unwrap_or(&empty);
        let mut fields = defaults();
        for key in SETTINGS_KEYS {
            if let (Some(value), Some(base)) = (saved.get(key), fields.get(key))
                && js_typeof(value) == js_typeof(base)
            {
                fields.insert(key, value.clone());
            }
        }
        if fields
            .get("perModel")
            .and_then(JsonValue::as_object)
            .is_none()
        {
            fields.insert("perModel", JsonObject::new());
        }
        if !matches!(
            fields.get("mode").and_then(JsonValue::as_str),
            Some("chat" | "developer")
        ) {
            fields.insert("mode", "chat");
        }
        let folders: Vec<JsonValue> = fields
            .get("allowedFolders")
            .and_then(JsonValue::as_array)
            .map(|list| {
                list.iter()
                    .filter(|f| f.as_str().is_some_and(|s| js_len(s) < 1000))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        fields.insert("allowedFolders", folders);
        let lookups_ok = fields
            .get("maxLookups")
            .and_then(js_integer)
            .is_some_and(|n| (1.0..=50.0).contains(&n));
        if !lookups_ok {
            fields.insert("maxLookups", 10u64);
        }
        let skills = clean_skill_prefs(fields.get("skills").unwrap_or(&JsonValue::Null));
        fields.insert("skills", skills);
        // Kept, not dropped (see the module docs).
        for (key, value) in saved.iter() {
            if !SETTINGS_KEYS.contains(&key) {
                fields.insert(key, value.clone());
            }
        }
        Self { fields }
    }

    fn text(&self, key: &str) -> &str {
        self.fields
            .get(key)
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
    }

    /// `system`, `dark` or `light` when set through the app; a hand-edited file may hold any
    /// text (LOCAL keeps it too), which the page treats as `system`.
    pub fn theme(&self) -> &str {
        self.text("theme")
    }

    pub fn system_prompt(&self) -> &str {
        self.text("systemPrompt")
    }

    pub fn show_reasoning(&self) -> bool {
        self.fields
            .get("showReasoning")
            .and_then(JsonValue::as_bool)
            == Some(true)
    }

    /// The default model. Any text when hand-edited; checked when it is used.
    pub fn model(&self) -> &str {
        self.text("model")
    }

    pub fn mode(&self) -> &str {
        self.text("mode")
    }

    pub fn max_lookups(&self) -> u64 {
        self.fields
            .get("maxLookups")
            .and_then(js_integer)
            .map_or(10, |n| n as u64)
    }

    pub fn allowed_folders(&self) -> Vec<&str> {
        self.fields
            .get("allowedFolders")
            .and_then(JsonValue::as_array)
            .map(|l| l.iter().filter_map(JsonValue::as_str).collect())
            .unwrap_or_default()
    }

    /// `{ [model]: { think, options } }` as stored.
    pub fn per_model(&self) -> &JsonObject {
        self.fields
            .get("perModel")
            .and_then(JsonValue::as_object)
            .expect("perModel is always an object once cleaned")
    }

    pub fn per_model_mut(&mut self) -> &mut JsonObject {
        self.fields
            .get_mut("perModel")
            .and_then(JsonValue::as_object_mut)
            .expect("perModel is always an object once cleaned")
    }

    /// One model's choices as LOCAL's `resolveModel` reads them.
    pub fn model_prefs(&self, model: &str) -> ModelPrefs {
        let Some(prefs) = self.per_model().get(model).and_then(JsonValue::as_object) else {
            return ModelPrefs::default();
        };
        ModelPrefs {
            think: prefs.get("think") == Some(&JsonValue::Bool(true)),
            options: prefs
                .get("options")
                .and_then(JsonValue::as_object)
                .cloned()
                .unwrap_or_default(),
        }
    }

    /// Any stored value by its key (LOCAL's keys and unknown ones).
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        self.fields.get(key)
    }

    /// Sets a top-level value as `Object.assign` would: an existing key keeps its place. The
    /// caller validates first, as LOCAL's routes do.
    pub fn set(&mut self, key: &str, value: impl Into<JsonValue>) {
        self.fields.insert(key, value);
    }

    /// Everything as written to the file, unknown keys included.
    pub fn to_value(&self) -> JsonValue {
        JsonValue::Object(self.fields.clone())
    }

    /// LOCAL's settings object: its ten keys only, in its order.
    pub fn public_value(&self) -> JsonValue {
        let mut o = JsonObject::new();
        for key in SETTINGS_KEYS {
            if let Some(v) = self.fields.get(key) {
                o.insert(key, v.clone());
            }
        }
        JsonValue::Object(o)
    }

    /// Observatory's own switch (not LOCAL's): pause before each Developer-mode lookup and ask.
    /// Off unless saved as `true`.
    pub fn ask_before_lookup(&self) -> bool {
        self.fields.get(ASK_BEFORE_LOOKUP) == Some(&JsonValue::Bool(true))
    }

    /// Observatory's own interface choices (not LOCAL's), cleaned: every known key present,
    /// a saved value kept only when it is one of the allowed ones.
    pub fn interface(&self) -> JsonObject {
        let empty = JsonObject::new();
        let saved = self
            .fields
            .get(INTERFACE)
            .and_then(JsonValue::as_object)
            .unwrap_or(&empty);
        let mut o = JsonObject::new();
        for (key, allowed, default) in INTERFACE_CHOICES {
            let value = saved
                .get(key)
                .and_then(JsonValue::as_str)
                .filter(|v| allowed.contains(v))
                .unwrap_or(default);
            o.insert(key, value);
        }
        o.insert(
            "composerHint",
            saved.get("composerHint") != Some(&JsonValue::Bool(false)),
        );
        o
    }

    /// What the app's pages get: LOCAL's keys ([`Settings::public_value`]) followed by
    /// Observatory's own (`askBeforeLookup`, `interface`), always present and cleaned. LOCAL
    /// ignores keys it does not know, so the file stays LOCAL-compatible.
    pub fn app_value(&self) -> JsonValue {
        let mut o = match self.public_value() {
            JsonValue::Object(o) => o,
            _ => JsonObject::new(),
        };
        o.insert(ASK_BEFORE_LOOKUP, self.ask_before_lookup());
        o.insert(INTERFACE, self.interface());
        JsonValue::Object(o)
    }
}

/// Observatory's own top-level key: ask before each lookup (Developer mode).
pub const ASK_BEFORE_LOOKUP: &str = "askBeforeLookup";
/// Observatory's own top-level key: the Interface tab's choices.
pub const INTERFACE: &str = "interface";
/// The Interface tab's text choices: `(key, allowed values, default)`. `composerHint` (a
/// switch, default on) is the one other key.
pub const INTERFACE_CHOICES: [(&str, &[&str], &str); 3] = [
    (
        "textSize",
        &["small", "default", "large", "larger"],
        "default",
    ),
    ("density", &["comfortable", "compact"], "comfortable"),
    ("sendKey", &["enter", "ctrl-enter"], "enter"),
];

/// `<data>/settings.json`. Safe to share between threads; updates never overlap.
#[derive(Debug)]
pub struct SettingsStore {
    file: PathBuf,
    lock: Mutex<()>,
}

/// What reading the file found.
enum Saved {
    Missing,
    Damaged,
    Value(JsonValue),
}

impl SettingsStore {
    /// Settings in `data_dir/settings.json`. Creates `data_dir` if needed; the file itself is
    /// written on the first save.
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self> {
        let dir = data_dir.as_ref();
        fs::create_dir_all(dir).map_err(|e| ChatError::io("create the data folder", dir, e))?;
        Ok(Self {
            file: dir.join("settings.json"),
            lock: Mutex::new(()),
        })
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    fn read(&self) -> Result<Saved> {
        let bytes = match fs::read(&self.file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Saved::Missing),
            Err(e) => return Err(ChatError::io("read", &self.file, e)),
        };
        Ok(match JsonValue::parse(&String::from_utf8_lossy(&bytes)) {
            Ok(value) => Saved::Value(value),
            Err(_) => Saved::Damaged,
        })
    }

    /// The cleaned settings (the defaults when there is no file yet or it is damaged).
    pub fn get(&self) -> Result<Settings> {
        Ok(match self.read()? {
            Saved::Value(v) => Settings::clean(&v),
            Saved::Missing | Saved::Damaged => Settings::default(),
        })
    }

    /// Reads, changes and saves the settings under one lock, as LOCAL's `update(fn)`. The
    /// change must already be validated. Returns the saved settings.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> Result<Settings> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut settings = match self.read()? {
            Saved::Value(v) => Settings::clean(&v),
            Saved::Missing => Settings::default(),
            Saved::Damaged => {
                // Keep the damaged file for a person to look at instead of overwriting it.
                let backup = self.file.with_file_name("settings.damaged.json");
                fs::rename(&self.file, &backup)
                    .map_err(|e| ChatError::io("set aside the damaged", &self.file, e))?;
                Settings::default()
            }
        };
        change(&mut settings);
        write_atomic(
            &self.file,
            settings.to_value().to_pretty_string().as_bytes(),
        )?;
        Ok(settings)
    }
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
