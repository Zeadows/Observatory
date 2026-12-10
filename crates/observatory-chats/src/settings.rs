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
//! - **A damaged file** (not JSON), or one whose values had to be replaced because they were
//!   of the wrong kind, reads as the defaults instead of failing every request. Before the
//!   next save replaces it, it is copied to `settings.damaged-<time>.json` (never over an
//!   earlier copy). [`SettingsStore::file_state`] says so for the Settings page.
//!
//! Through the LOCAL v1 layer (`local_v1`): a leading byte-order mark is accepted, and a file
//! from a newer version is read but never saved over.

use crate::error::{ChatError, Result};
use crate::ids::iso_timestamp;
use crate::json::{JsonObject, JsonValue};
use crate::local_v1::{self, VersionCheck};
use crate::store::write_atomic;
use std::collections::HashSet;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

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

    /// `system`, `dark` or `light` when set through the app (S12b adds the presets `midnight`,
    /// `high-contrast` and `warm`; LOCAL reads those as `system`); a hand-edited file may hold any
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

    /// S12b: the stored `appearance` object as saved (an empty object when missing or not an
    /// object). Not checked here: the app's settings service cleans it before anyone sees it.
    pub fn appearance_raw(&self) -> JsonObject {
        self.fields
            .get(APPEARANCE)
            .and_then(JsonValue::as_object)
            .cloned()
            .unwrap_or_default()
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
        for (key, default) in INTERFACE_SWITCHES {
            let value = saved
                .get(key)
                .and_then(JsonValue::as_bool)
                .unwrap_or(default);
            o.insert(key, value);
        }
        o
    }

    /// S10: the pop-out Monitor window's remembered state, cleaned: `alwaysOnTop` (default
    /// off) and its last position and size (`x`, `y` in physical pixels, `width`, `height` in
    /// logical pixels), each a whole number or null when it was never saved or is odd. Written
    /// only by the core (never through `settings_save`), so it is not in
    /// [`Settings::app_value`]; the page asks `monitor_window_status`.
    pub fn monitor_window(&self) -> JsonObject {
        let empty = JsonObject::new();
        let saved = self
            .fields
            .get(MONITOR_WINDOW)
            .and_then(JsonValue::as_object)
            .unwrap_or(&empty);
        let mut o = JsonObject::new();
        o.insert(
            "alwaysOnTop",
            saved.get("alwaysOnTop") == Some(&JsonValue::Bool(true)),
        );
        for key in ["x", "y", "width", "height"] {
            let value = saved
                .get(key)
                .and_then(JsonValue::as_f64)
                .filter(|v| v.is_finite() && v.fract() == 0.0 && v.abs() <= 100_000.0);
            o.insert(
                key,
                value.map_or(JsonValue::Null, |v| JsonValue::from(v as i64)),
            );
        }
        o
    }

    /// S8a: the Local AI switches, cleaned: `startOnOpen` (default off), `stopOnClose`
    /// (default on; it only ever stops what Observatory started) and, since S8b,
    /// `allowUnsigned` (default off).
    pub fn local_ai(&self) -> JsonObject {
        let empty = JsonObject::new();
        let saved = self
            .fields
            .get(LOCAL_AI)
            .and_then(JsonValue::as_object)
            .unwrap_or(&empty);
        let mut o = JsonObject::new();
        for (key, default) in LOCAL_AI_DEFAULTS {
            let value = saved
                .get(key)
                .and_then(JsonValue::as_bool)
                .unwrap_or(default);
            o.insert(key, value);
        }
        o
    }

    /// One Local AI switch (see [`Settings::local_ai`]).
    pub fn local_ai_flag(&self, key: &str) -> bool {
        self.local_ai()
            .get(key)
            .and_then(JsonValue::as_bool)
            .unwrap_or(false)
    }

    /// S8a: the setup's saved progress, cleaned. `"skip"` (an advanced owner never wants it),
    /// `null` when it was never started, or `{ state, step, path, noticeDismissed }` with each
    /// value one of the allowed ones (an odd value falls back on its own).
    pub fn setup(&self) -> JsonValue {
        match self.fields.get(SETUP) {
            Some(JsonValue::String(s)) if s == SETUP_SKIP => JsonValue::from(SETUP_SKIP),
            Some(JsonValue::Object(saved)) => {
                let mut o = JsonObject::new();
                for (key, allowed, default) in SETUP_CHOICES {
                    let value = saved
                        .get(key)
                        .and_then(JsonValue::as_str)
                        .filter(|v| allowed.contains(v))
                        .unwrap_or(default);
                    o.insert(key, value);
                }
                o.insert(
                    "noticeDismissed",
                    saved.get("noticeDismissed") == Some(&JsonValue::Bool(true)),
                );
                JsonValue::Object(o)
            }
            _ => JsonValue::Null,
        }
    }

    /// S8a: how often to remind about a backup (`off`, `weekly`, `monthly`; default off).
    pub fn backup_reminder(&self) -> &str {
        let saved = self.text(BACKUP_REMINDER);
        BACKUP_REMINDERS
            .iter()
            .copied()
            .find(|r| *r == saved)
            .unwrap_or(BACKUP_REMINDERS[0])
    }

    /// S8b: the update choices, cleaned: `mode` (`ask`: check at start-up, then ask before
    /// downloading; `download`: check and download at start-up, then ask to restart; `off`:
    /// never check by itself; default `ask`) and `disclosed` (whether the owner has been told
    /// what the check sends; nothing is checked at start-up until then; default false).
    pub fn updates(&self) -> JsonObject {
        let empty = JsonObject::new();
        let saved = self
            .fields
            .get(UPDATES)
            .and_then(JsonValue::as_object)
            .unwrap_or(&empty);
        let mode = saved
            .get("mode")
            .and_then(JsonValue::as_str)
            .filter(|m| UPDATE_MODES.contains(m))
            .unwrap_or(UPDATE_MODES[0]);
        let mut o = JsonObject::new();
        o.insert("mode", mode);
        o.insert(
            "disclosed",
            saved.get("disclosed") == Some(&JsonValue::Bool(true)),
        );
        o
    }

    /// The update mode (see [`Settings::updates`]).
    pub fn update_mode(&self) -> String {
        self.updates()
            .get("mode")
            .and_then(JsonValue::as_str)
            .unwrap_or(UPDATE_MODES[0])
            .to_owned()
    }

    /// S8a: when "Back up now…" last wrote a backup (an ISO time written by the core), or
    /// null.
    pub fn last_backup_at(&self) -> JsonValue {
        match self.fields.get(LAST_BACKUP_AT) {
            Some(JsonValue::String(s)) if is_iso_time(s) => JsonValue::from(s.as_str()),
            _ => JsonValue::Null,
        }
    }

    /// What the app's pages get: LOCAL's keys ([`Settings::public_value`]) followed by
    /// Observatory's own (`askBeforeLookup`, `interface`, and since S8a `localAi`, `setup`,
    /// `backupReminder`, `lastBackupAt`, and since S8b `updates`), always present and cleaned. LOCAL ignores keys it
    /// does not know, so the file stays LOCAL-compatible.
    pub fn app_value(&self) -> JsonValue {
        let mut o = match self.public_value() {
            JsonValue::Object(o) => o,
            _ => JsonObject::new(),
        };
        o.insert(ASK_BEFORE_LOOKUP, self.ask_before_lookup());
        o.insert(INTERFACE, self.interface());
        o.insert(LOCAL_AI, self.local_ai());
        o.insert(SETUP, self.setup());
        o.insert(BACKUP_REMINDER, self.backup_reminder());
        o.insert(LAST_BACKUP_AT, self.last_backup_at());
        o.insert(UPDATES, self.updates());
        JsonValue::Object(o)
    }
}

/// `2026-12-09T14:32:05.123Z`-shaped text (what `now_iso` writes), checked by shape only.
fn is_iso_time(s: &str) -> bool {
    let b = s.as_bytes();
    (20..=30).contains(&b.len())
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b'T'
        && b.last() == Some(&b'Z')
        && b.iter().all(|c| c.is_ascii_digit() || b"-:.TZ".contains(c))
}

/// S8a: Observatory's own top-level key: the Local AI switches.
pub const LOCAL_AI: &str = "localAi";
/// The Local AI switches and their defaults.
/// S8b adds `allowUnsigned` ("Allow an unsigned Ollama", off; the app turns it on only after a
/// native confirmation).
pub const LOCAL_AI_DEFAULTS: [(&str, bool); 3] = [
    ("startOnOpen", false),
    ("stopOnClose", true),
    ("allowUnsigned", false),
];
/// S8b: Observatory's own top-level key: the update choices (see [`Settings::updates`]).
pub const UPDATES: &str = "updates";
/// The update modes; the first is the default.
pub const UPDATE_MODES: [&str; 3] = ["ask", "download", "off"];
/// S8a: Observatory's own top-level key: the setup's progress (or `"skip"`).
pub const SETUP: &str = "setup";
/// The value an advanced owner can write by hand so the setup never shows.
pub const SETUP_SKIP: &str = "skip";
/// The setup's steps, in order.
pub const SETUP_STEPS: [&str; 8] = [
    "welcome", "system", "ollama", "model", "find", "prefs", "tour", "done",
];
/// The setup object's text keys: `(key, allowed values, default)`.
pub const SETUP_CHOICES: [(&str, &[&str], &str); 3] = [
    ("state", &["active", "paused", "done", "skipped"], "paused"),
    ("step", &SETUP_STEPS, "welcome"),
    ("path", &["recommended", "custom"], "recommended"),
];
/// S8a: Observatory's own top-level key: the backup reminder.
pub const BACKUP_REMINDER: &str = "backupReminder";
/// Its values; the first is the default.
pub const BACKUP_REMINDERS: [&str; 3] = ["off", "weekly", "monthly"];
/// S8a: Observatory's own top-level key, written only by the core after "Back up now…".
pub const LAST_BACKUP_AT: &str = "lastBackupAt";

/// S10: Observatory's own top-level key, written only by the core: the pop-out Monitor
/// window's "always on top" switch and its last position and size.
pub const MONITOR_WINDOW: &str = "monitorWindow";

/// Observatory's own top-level key: ask before each lookup (Developer mode).
pub const ASK_BEFORE_LOOKUP: &str = "askBeforeLookup";
/// Observatory's own top-level key: the Interface tab's choices.
pub const INTERFACE: &str = "interface";
/// The Interface tab's text choices: `(key, allowed values, default)`. Its other keys are the
/// switches in [`INTERFACE_SWITCHES`].
pub const INTERFACE_CHOICES: [(&str, &[&str], &str); 12] = [
    (
        "textSize",
        &["small", "default", "large", "larger"],
        "default",
    ),
    ("density", &["comfortable", "compact"], "comfortable"),
    ("sendKey", &["enter", "ctrl-enter"], "enter"),
    // S8a: the side chat when the Chat page opens. S12a (owner): closed by default, and kept as
    // left only for the rest of that window's session (the page's sessionStorage). The old
    // "remember" value (across restarts) is gone: a saved one reads as the default.
    ("sideChat", &["closed", "open"], "closed"),
    // S12a: how wide the conversation may grow: a comfortable reading width, wide, or the
    // whole window.
    ("chatWidth", &["comfortable", "wide", "full"], "comfortable"),
    // S12b (Settings › Appearance): the font ("default" is the app's own system font), the line
    // spacing, and the bounded layout choices: the sidebar's side and how it starts, where the
    // status chip sits, the Monitor strip's place (on or off is `monitorStrip`) and motion
    // ("reduced" stops animations as Windows' own setting does).
    (
        "fontFamily",
        &[
            "default", "system", "arial", "verdana", "tahoma", "georgia", "mono",
        ],
        "default",
    ),
    ("lineSpacing", &["compact", "default", "relaxed"], "default"),
    ("sidebarSide", &["left", "right"], "left"),
    ("sidebarStart", &["remember", "open", "folded"], "remember"),
    ("statusChip", &["right", "left"], "right"),
    ("stripPlace", &["top", "bottom"], "top"),
    ("motion", &["system", "reduced"], "system"),
];
/// The Interface tab's on/off switches: `(key, default)`. The key hint under the message box,
/// (S10) the Monitor strip on the Chat page, and (S11) drawing LaTeX maths and colouring code
/// blocks in replies.
/// S12b: which chips the message box shows (`chip…`, all on by default). The permission chip is
/// not one of them: it always shows, so Developer mode can never be hidden.
pub const INTERFACE_SWITCHES: [(&str, bool); 9] = [
    ("composerHint", true),
    ("monitorStrip", false),
    ("renderMaths", true),
    ("colourCode", true),
    ("chipAttach", true),
    ("chipThinking", true),
    ("chipContext", true),
    ("chipModel", true),
    ("chipSideChat", true),
];
/// S12b: Observatory's own top-level key: the custom theme (token overrides), custom CSS, and
/// the saved themes and profiles. Stored as the app's settings service checked it; the service
/// checks it again on every read (a hand-edited file), so this crate only keeps an object.
pub const APPEARANCE: &str = "appearance";

/// `<data>/settings.json`. Safe to share between threads; updates never overlap.
#[derive(Debug)]
pub struct SettingsStore {
    file: PathBuf,
    lock: Mutex<()>,
}

/// What reading the file found.
enum Saved {
    Missing,
    /// Not JSON. The bytes, for the set-aside copy.
    Damaged(Vec<u8>),
    /// JSON, with the bytes as read.
    Value(JsonValue, Vec<u8>),
}

/// The state of `settings.json` itself, for a notice on the Settings page. Everything is
/// `None` / empty when the file is fine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsFileState {
    /// Set when the file is from a newer version: it is read but never saved over.
    pub read_only: Option<String>,
    /// Set when the file is damaged or has values of the wrong kind (the defaults are used
    /// for them); the next save keeps a copy of it first.
    pub problem: Option<String>,
    /// Earlier copies set aside (`settings.damaged*.json`), oldest name first.
    pub set_aside: Vec<String>,
}

impl SettingsFileState {
    pub fn is_fine(&self) -> bool {
        self.read_only.is_none() && self.problem.is_none() && self.set_aside.is_empty()
    }
}

/// Whether cleaning had to replace something the file holds: it is not an object, or a known
/// key has a value of the wrong kind or one LOCAL's rules refuse. A key that is simply missing
/// is not a problem (LOCAL fills in the default too). For `skills`, only a value that is not
/// an object counts (its lists are tidied quietly, as LOCAL does).
fn replaced_something(saved: &JsonValue, cleaned: &Settings) -> bool {
    let Some(saved) = saved.as_object() else {
        return true;
    };
    SETTINGS_KEYS
        .iter()
        .any(|&key| match (saved.get(key), cleaned.fields.get(key)) {
            (None, _) => false,
            (Some(v), _) if key == "skills" => v.as_object().is_none(),
            (Some(v), Some(clean)) => v != clean,
            (Some(_), None) => true,
        })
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

    /// Runs `f` while holding the settings lock, so no save happens meanwhile (S3: a backup
    /// copies the file this way).
    pub fn with_lock<T>(&self, f: impl FnOnce(&Path) -> T) -> T {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&self.file)
    }

    fn read(&self) -> Result<Saved> {
        let bytes = match fs::read(&self.file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Saved::Missing),
            Err(e) => return Err(ChatError::io("read", &self.file, e)),
        };
        // A leading byte-order mark is accepted (local_v1::file_text).
        Ok(match local_v1::decode_json(&bytes) {
            Ok(value) => Saved::Value(value, bytes),
            Err(_) => Saved::Damaged(bytes),
        })
    }

    /// The cleaned settings (the defaults when there is no file yet or it is damaged). A file
    /// from a newer version is read the same way; it is only never saved over.
    pub fn get(&self) -> Result<Settings> {
        Ok(match self.read()? {
            Saved::Value(v, _) => Settings::clean(&v),
            Saved::Missing | Saved::Damaged(_) => Settings::default(),
        })
    }

    /// What is wrong with the file, if anything (see [`SettingsFileState`]).
    pub fn file_state(&self) -> Result<SettingsFileState> {
        let mut state = SettingsFileState {
            set_aside: self.set_aside_copies(),
            ..SettingsFileState::default()
        };
        match self.read()? {
            Saved::Missing => {}
            Saved::Damaged(_) => {
                state.problem = Some(
                    "settings.json is damaged (it is not valid JSON), so the defaults are in use. Your next change keeps a copy of it first, named settings.damaged-<time>.json."
                        .to_owned(),
                );
            }
            Saved::Value(v, _) => {
                if let VersionCheck::ReadOnly(reason) = settings_version(&v) {
                    state.read_only = Some(reason);
                } else if replaced_something(&v, &Settings::clean(&v)) {
                    state.problem = Some(
                        "settings.json has values of the wrong kind, so the defaults are used for them. Your next change keeps a copy of it first, named settings.damaged-<time>.json."
                            .to_owned(),
                    );
                }
            }
        }
        Ok(state)
    }

    /// The names of earlier set-aside copies in the data folder, sorted.
    fn set_aside_copies(&self) -> Vec<String> {
        let Some(dir) = self.file.parent() else {
            return Vec::new();
        };
        let mut names: Vec<String> = fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|n| n.starts_with("settings.damaged") && n.ends_with(".json"))
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// Keeps `bytes` (the file as it was) as `settings.damaged-<time>.json`, never over an
    /// earlier copy, flushed to the disk before anything replaces the original.
    fn set_aside(&self, bytes: &[u8]) -> Result<PathBuf> {
        let dir = self.file.parent().unwrap_or(Path::new("."));
        let stamp = iso_timestamp(SystemTime::now())
            .replace(['-', ':'], "")
            .replace('.', "-");
        let mut n = 1u32;
        loop {
            let name = if n == 1 {
                format!("settings.damaged-{stamp}.json")
            } else {
                format!("settings.damaged-{stamp}-{n}.json")
            };
            let path = dir.join(name);
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    let written = file.write_all(bytes).and_then(|()| file.sync_all());
                    if let Err(e) = written {
                        drop(file);
                        let _ = fs::remove_file(&path);
                        return Err(ChatError::io("keep a copy of", &self.file, e));
                    }
                    return Ok(path);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(ChatError::io("keep a copy of", &self.file, e)),
            }
        }
    }

    /// Reads, changes and saves the settings under one lock, as LOCAL's `update(fn)`. The
    /// change must already be validated. Returns the saved settings.
    ///
    /// A damaged file, or one with values of the wrong kind, is copied aside first (see
    /// [`Self::file_state`]); if the copy fails, nothing is saved. A file from a newer version
    /// is never saved over ([`ChatError::ReadOnly`]).
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> Result<Settings> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut settings = match self.read()? {
            Saved::Value(v, bytes) => {
                if let VersionCheck::ReadOnly(reason) = settings_version(&v) {
                    return Err(ChatError::ReadOnly {
                        path: self.file.clone(),
                        reason,
                    });
                }
                let settings = Settings::clean(&v);
                if replaced_something(&v, &settings) {
                    self.set_aside(&bytes)?;
                }
                settings
            }
            Saved::Missing => Settings::default(),
            Saved::Damaged(bytes) => {
                // Keep the damaged file for a person to look at instead of overwriting it.
                self.set_aside(&bytes)?;
                Settings::default()
            }
        };
        change(&mut settings);
        write_atomic(
            &self.file,
            local_v1::encode_json(&settings.to_value()).as_bytes(),
        )?;
        Ok(settings)
    }
}

/// Whether a settings value may be saved over by this build.
fn settings_version(saved: &JsonValue) -> VersionCheck {
    local_v1::check_version(
        saved.as_object().and_then(|o| o.get("version")),
        local_v1::SETTINGS_VERSION,
        "settings file",
    )
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
