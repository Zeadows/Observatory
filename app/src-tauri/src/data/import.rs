//! Import from LOCAL: chats, attached files and settings copied in from LOCAL's data folder
//! (`S:\AI\LOCAL\app\data` by default: `DATA_DIR` in LOCAL's `server/config.js` is the app
//! folder's `data`). Independent of Tauri; [`crate::data::bridge`] wraps it in commands.
//!
//! Rules:
//! - LOCAL's folder is only ever read: folders are listed and files opened with `fs::read`
//!   (read-only). Nothing there is written, renamed or deleted (a test compares every byte and
//!   modification time before and after).
//! - Nothing is read until the owner presses a button: [`ImportService::default_path`] only
//!   asks whether the default folder exists.
//! - A dry run ([`ImportService::preview`]) does every check and reports exactly what the
//!   import would do, file by file, without writing anything.
//! - Chats are copied byte for byte by `ChatStore::import_from`, attached files in LOCAL's own
//!   layout by `UploadStore::import_from`. Anything already here is left alone, so a second
//!   import copies nothing.
//! - Settings: only keys LOCAL's file has, and only values this app would accept. A setting
//!   still at its default here takes LOCAL's value. A setting changed in both apps is a
//!   conflict: the owner chooses "Keep Observatory's" or "Use LOCAL's". Per-model settings are
//!   merged model by model the same way. When nothing would change the file is not written.
//! - Never imported (security review 2026-12-09): the mode (Developer mode is only ever
//!   switched on by the owner), a lookup limit outside 1–50, and any allowed folder the app's
//!   own rules refuse (a whole drive, a network share, a system folder…). The report names
//!   every folder and shows the start of LOCAL's custom instructions, so the owner sees what
//!   the model would be told.
//! - The log gets one line per run with counts and the folder, never any content.

use crate::applog::Logger;
use crate::chat::service::check_model_name;
use crate::data::usage::check_folder;
use crate::dev::policy::check_folder_to_allow;
use observatory_chats::{
    ChatStore, ImportReport, JsonObject, JsonValue, SETTINGS_KEYS, Settings, SettingsStore,
    SkippedFile, UploadImportReport, UploadStore,
};
use observatory_ollama::filter_options;
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// LOCAL's default data folder (`APP_ROOT/data` in its `server/config.js`). LOCAL can be told
/// to use another folder with an environment variable, which Observatory never reads.
pub const LOCAL_DEFAULT_DATA_DIR: &str = r"S:\AI\LOCAL\app\data";

/// LOCAL's `MAX_SYSTEM_PROMPT_CHARS`.
const MAX_SYSTEM_PROMPT_CHARS: usize = 20_000;

/// Which value wins when a setting was changed in both apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Winner {
    Observatory,
    Local,
}

impl Winner {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "observatory" => Ok(Self::Observatory),
            "local" => Ok(Self::Local),
            _ => Err("Choose which settings win: observatory or local".to_owned()),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Observatory => "observatory",
            Self::Local => "local",
        }
    }
}

/// One settings key (or one model's settings) and what happens to it.
#[derive(Clone, Debug, PartialEq)]
struct Change {
    key: String,
    label: String,
    /// `import`, `same`, `keep`, `use-local` or `skip`.
    action: &'static str,
    detail: String,
    /// The value to write (for `import` and `use-local`).
    value: Option<JsonValue>,
    /// Set for a per-model entry.
    model: Option<String>,
}

fn label_of(key: &str) -> &'static str {
    match key {
        "theme" => "Theme",
        "systemPrompt" => "Custom instructions",
        "showReasoning" => "Show reasoning",
        "model" => "Model for new messages",
        "mode" => "Mode (chat or developer)",
        "allowedFolders" => "Developer folders",
        "maxLookups" => "Lookups per reply",
        "skills" => "Skills switched on or off",
        _ => "Setting",
    }
}

/// JavaScript's `typeof` for a JSON value.
fn js_type(v: &JsonValue) -> &'static str {
    match v {
        JsonValue::Bool(_) => "boolean",
        JsonValue::Number(_) => "number",
        JsonValue::String(_) => "string",
        _ => "object",
    }
}

/// A short description of a value for the report (a prompt is described by its length here;
/// [`prompt_preview`] adds the start of LOCAL's text).
fn describe(key: &str, v: Option<&JsonValue>) -> String {
    let Some(v) = v else {
        return "not set".to_owned();
    };
    match key {
        "systemPrompt" => {
            let n = v.as_str().map_or(0, |s| s.chars().count());
            if n == 0 {
                "none".to_owned()
            } else {
                format!("{n} characters")
            }
        }
        "showReasoning" => if v.as_bool() == Some(true) {
            "on"
        } else {
            "off"
        }
        .to_owned(),
        "allowedFolders" => {
            let n = v.as_array().map_or(0, Vec::len);
            if n == 0 {
                "none".to_owned()
            } else {
                format!("{n} folder{}", if n == 1 { "" } else { "s" })
            }
        }
        "skills" => {
            let o = v.as_object();
            let off = o
                .and_then(|o| o.get("off"))
                .and_then(JsonValue::as_array)
                .map_or(0, Vec::len);
            let on = o.and_then(|o| o.get("enabled")) != Some(&JsonValue::Bool(false));
            format!("skills {}, {off} turned off", if on { "on" } else { "off" })
        }
        "perModel" => {
            let o = v.as_object();
            let think = o.and_then(|o| o.get("think")).and_then(JsonValue::as_bool);
            let n = o
                .and_then(|o| o.get("options"))
                .and_then(JsonValue::as_object)
                .map_or(0, JsonObject::len);
            let mut parts = Vec::new();
            if let Some(t) = think {
                parts.push(format!("thinking {}", if t { "on" } else { "off" }));
            }
            parts.push(format!("{n} option{}", if n == 1 { "" } else { "s" }));
            parts.join(", ")
        }
        _ => match v {
            JsonValue::String(s) => s.clone(),
            JsonValue::Number(n) => n.to_string(),
            JsonValue::Bool(b) => b.to_string(),
            _ => "set".to_owned(),
        },
    }
}

/// Whether this app would accept LOCAL's (cleaned) value; the reason when not.
fn usable(key: &str, v: &JsonValue) -> Result<(), String> {
    match key {
        "theme" if !matches!(v.as_str(), Some("system" | "dark" | "light")) => {
            Err("LOCAL's theme is not system, dark or light".to_owned())
        }
        "systemPrompt"
            if v.as_str()
                .is_some_and(|s| s.encode_utf16().count() > MAX_SYSTEM_PROMPT_CHARS) =>
        {
            Err("LOCAL's custom instructions are over 20,000 characters".to_owned())
        }
        "model" => check_model_name(v.as_str().unwrap_or_default())
            .map_err(|_| "LOCAL's model name is not valid".to_owned()),
        _ => Ok(()),
    }
}

/// One model's settings from LOCAL, reduced to what this app uses: `think` (true/false) and
/// `options` this app knows, with values in range.
fn clean_model_entry(v: &JsonValue) -> Option<JsonValue> {
    let o = v.as_object()?;
    let mut out = JsonObject::new();
    if let Some(JsonValue::Bool(b)) = o.get("think") {
        out.insert("think", *b);
    }
    if let Some(opts) = o.get("options").and_then(JsonValue::as_object) {
        let as_serde: Map<String, Value> = opts
            .iter()
            .map(|(k, v)| (k.to_owned(), v.to_serde_json()))
            .collect();
        let kept = filter_options(&as_serde);
        if !kept.is_empty() {
            let mut options = JsonObject::new();
            for (k, _) in opts.iter() {
                if kept.contains_key(k)
                    && let Some(v) = opts.get(k)
                {
                    options.insert(k, v.clone());
                }
            }
            out.insert("options", options);
        }
    }
    (!out.is_empty()).then_some(JsonValue::Object(out))
}

fn decide(
    winner: Winner,
    local: &JsonValue,
    here: Option<&JsonValue>,
    default: Option<&JsonValue>,
) -> &'static str {
    if Some(local) == here {
        "same"
    } else if here == default {
        "import"
    } else if winner == Winner::Local {
        "use-local"
    } else {
        "keep"
    }
}

/// What importing LOCAL's settings (`raw`, the file as read) into `here` would change.
fn plan_settings(raw: &JsonObject, here: &Settings, winner: Winner) -> Vec<Change> {
    let local = Settings::clean(&JsonValue::Object(raw.clone()));
    let defaults = Settings::default();
    let mut changes = Vec::new();
    for key in SETTINGS_KEYS.iter().skip(1) {
        let Some(raw_v) = raw.get(key) else { continue };
        let default = defaults.get(key);
        if default.is_some_and(|d| js_type(d) != js_type(raw_v)) {
            changes.push(Change {
                key: (*key).to_owned(),
                label: label_of(key).to_owned(),
                action: "skip",
                detail: format!("LOCAL's value is not a {}", default.map_or("", js_type)),
                value: None,
                model: None,
            });
            continue;
        }
        if *key == "perModel" {
            for (name, entry) in local.per_model().iter() {
                let label = format!("Settings for {name}");
                let skip = |detail: &str| Change {
                    key: format!("perModel.{name}"),
                    label: label.clone(),
                    action: "skip",
                    detail: detail.to_owned(),
                    value: None,
                    model: Some(name.to_owned()),
                };
                if check_model_name(name).is_err() {
                    changes.push(skip("LOCAL's model name is not valid"));
                    continue;
                }
                let Some(clean) = clean_model_entry(entry) else {
                    changes.push(skip("nothing this app can use"));
                    continue;
                };
                let mine = here.per_model().get(name);
                let action = decide(winner, &clean, mine, None);
                changes.push(Change {
                    key: format!("perModel.{name}"),
                    label,
                    action,
                    detail: format!(
                        "LOCAL: {} · here: {}",
                        describe("perModel", Some(&clean)),
                        mine.map_or_else(|| "none".to_owned(), |m| describe("perModel", Some(m)))
                    ),
                    value: Some(clean),
                    model: Some(name.to_owned()),
                });
            }
            continue;
        }
        // Security review 2026-12-09: Developer mode is never switched on by an import, and
        // the lookup limit must already be in range in LOCAL's file.
        if let Some(reason) = never_imported(key, raw_v) {
            changes.push(Change {
                key: (*key).to_owned(),
                label: label_of(key).to_owned(),
                action: "skip",
                detail: reason,
                value: None,
                model: None,
            });
            continue;
        }
        if *key == "allowedFolders" {
            changes.push(plan_folders(raw_v, here, winner));
            continue;
        }
        let Some(local_v) = local.get(key) else {
            continue;
        };
        if let Err(reason) = usable(key, local_v) {
            changes.push(Change {
                key: (*key).to_owned(),
                label: label_of(key).to_owned(),
                action: "skip",
                detail: reason,
                value: None,
                model: None,
            });
            continue;
        }
        let mine = here.get(key);
        changes.push(Change {
            key: (*key).to_owned(),
            label: label_of(key).to_owned(),
            action: decide(winner, local_v, mine, default),
            detail: format!(
                "LOCAL: {} · here: {}{}",
                describe(key, Some(local_v)),
                describe(key, mine),
                prompt_preview(key, local_v)
            ),
            value: Some(local_v.clone()),
            model: None,
        });
    }
    changes
}

// ---- security review 2026-12-09 -----------------------------------------------------------

/// How much of LOCAL's custom instructions the report shows.
const PROMPT_PREVIEW_CHARS: usize = 200;

/// Settings an import never takes, or takes only in range: the reason when `raw` is refused.
fn never_imported(key: &str, raw: &JsonValue) -> Option<String> {
    match key {
        "mode" => Some(
            "Never imported: switch Developer mode on yourself in Settings › Developer".to_owned(),
        ),
        "maxLookups"
            if !raw
                .as_f64()
                .is_some_and(|n| n.fract() == 0.0 && (1.0..=50.0).contains(&n)) =>
        {
            Some("LOCAL's value is not a whole number from 1 to 50".to_owned())
        }
        _ => None,
    }
}

/// For custom instructions: the first [`PROMPT_PREVIEW_CHARS`] characters of LOCAL's text, so
/// the owner sees what the model would be told before importing it. Empty for other keys.
fn prompt_preview(key: &str, local: &JsonValue) -> String {
    let text = match (key, local.as_str()) {
        ("systemPrompt", Some(t)) if !t.trim().is_empty() => t.trim(),
        _ => return String::new(),
    };
    let mut preview: String = text
        .chars()
        .take(PROMPT_PREVIEW_CHARS)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if text.chars().count() > PROMPT_PREVIEW_CHARS {
        preview.push('…');
    }
    format!(" · LOCAL's text begins: “{preview}”")
}

/// LOCAL's allowed folders, each checked by the same rules as a folder the owner adds
/// ([`check_folder_to_allow`]). Only the ones that pass are imported (as their real paths);
/// the report names every folder, and the reason for each one left out.
fn plan_folders(raw: &JsonValue, here: &Settings, winner: Winner) -> Change {
    let mut kept: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    for item in raw.as_array().map(Vec::as_slice).unwrap_or_default() {
        let Some(text) = item.as_str() else {
            lines.push("left out a value that is not text".to_owned());
            continue;
        };
        if kept.len() >= crate::dev::service::MAX_FOLDERS {
            lines.push(format!(
                "left out {text}: up to {} folders",
                crate::dev::service::MAX_FOLDERS
            ));
            continue;
        }
        match check_folder_to_allow(text) {
            Ok(real) if kept.iter().any(|k| k.to_lowercase() == real.to_lowercase()) => {}
            Ok(real) => {
                lines.push(format!("adds {real}"));
                kept.push(real);
            }
            Err(reason) => lines.push(format!("left out {text}: {reason}")),
        }
    }
    let change = |action: &'static str, value: Option<JsonValue>, lines: &[String]| Change {
        key: "allowedFolders".to_owned(),
        label: label_of("allowedFolders").to_owned(),
        action,
        detail: if lines.is_empty() {
            "LOCAL: none".to_owned()
        } else {
            format!("LOCAL: {}", lines.join("; "))
        },
        value,
        model: None,
    };
    if kept.is_empty() {
        return change("skip", None, &lines);
    }
    let local_v = JsonValue::Array(kept.iter().map(|f| JsonValue::from(f.as_str())).collect());
    let defaults = Settings::default();
    let action = decide(
        winner,
        &local_v,
        here.get("allowedFolders"),
        defaults.get("allowedFolders"),
    );
    change(action, Some(local_v), &lines)
}

fn skipped_json(list: &[SkippedFile]) -> Vec<Value> {
    list.iter()
        .map(|s| json!({ "file": s.file, "reason": s.reason }))
        .collect()
}

fn chats_json(folder: &Path, r: &ImportReport) -> Value {
    let files =
        |ids: &[String]| -> Vec<String> { ids.iter().map(|i| format!("{i}.json")).collect() };
    json!({
        "folder": folder.display().to_string(),
        "found": true,
        "error": null,
        "imported": files(&r.imported),
        "existing": files(&r.skipped_existing),
        "damaged": skipped_json(&r.skipped_damaged),
        "ignored": r.ignored,
    })
}

fn uploads_json(folder: &Path, r: &UploadImportReport) -> Value {
    json!({
        "folder": folder.display().to_string(),
        "found": true,
        "error": null,
        "imported": r.imported,
        "existing": r.skipped_existing,
        "unsent": r.skipped_unsent,
        "damaged": skipped_json(&r.skipped_damaged),
        "ignored": r.ignored,
        "bytes": r.bytes,
    })
}

fn missing_part(folder: &Path) -> Value {
    json!({ "folder": folder.display().to_string(), "found": false, "error": null })
}

fn failed_part(folder: &Path, error: String) -> Value {
    json!({ "folder": folder.display().to_string(), "found": true, "error": error })
}

pub struct ImportService {
    data_dir: PathBuf,
    chats: ChatStore,
    uploads: UploadStore,
    settings: Arc<SettingsStore>,
    busy: Mutex<()>,
    log: Option<Arc<Logger>>,
}

impl ImportService {
    pub fn new(data_dir: &Path, settings: Arc<SettingsStore>) -> Result<Self, String> {
        Ok(Self {
            data_dir: data_dir.to_owned(),
            chats: ChatStore::open(data_dir).map_err(|e| e.to_string())?,
            uploads: UploadStore::new(data_dir),
            settings,
            busy: Mutex::new(()),
            log: None,
        })
    }

    pub fn with_logger(mut self, log: Arc<Logger>) -> Self {
        self.log = Some(log);
        self
    }

    /// LOCAL's default data folder and whether it exists. Nothing inside it is read.
    pub fn default_path(&self) -> Value {
        let path = Path::new(LOCAL_DEFAULT_DATA_DIR);
        json!({ "path": LOCAL_DEFAULT_DATA_DIR, "exists": path.is_dir() })
    }

    /// Checks the folder the owner named: a full path to an existing folder that is not this
    /// app's own and holds at least one of LOCAL's parts.
    fn source(&self, text: &str) -> Result<PathBuf, String> {
        let path = check_folder(text, LOCAL_DEFAULT_DATA_DIR)?;
        let meta = fs::metadata(&path).map_err(|_| "That folder does not exist".to_owned())?;
        if !meta.is_dir() {
            return Err("That is a file, not a folder".to_owned());
        }
        let real =
            fs::canonicalize(&path).map_err(|e| format!("That folder can't be opened ({e})"))?;
        if let Ok(own) = fs::canonicalize(&self.data_dir)
            && (real.starts_with(&own) || own.starts_with(&real))
        {
            return Err(
                "That is Observatory's own data folder. Choose LOCAL's data folder.".to_owned(),
            );
        }
        let has = |p: &str| real.join(p).exists();
        if !has("chats") && !has("uploads") && !has("settings.json") {
            return Err("No LOCAL data in that folder: it has no chats or uploads folder and no settings.json. LOCAL keeps them in the data folder inside its app folder.".to_owned());
        }
        Ok(path)
    }

    /// A dry run: what an import would do, file by file. Writes nothing.
    pub fn preview(&self, path: &str, winner: Winner) -> Result<Value, String> {
        self.import(path, winner, true)
    }

    /// Imports chats, attached files and settings. Safe to repeat: a second run imports nothing.
    pub fn run(&self, path: &str, winner: Winner) -> Result<Value, String> {
        self.import(path, winner, false)
    }

    fn import(&self, path: &str, winner: Winner, dry_run: bool) -> Result<Value, String> {
        let source = self.source(path)?;
        let Ok(_busy) = self.busy.try_lock() else {
            return Err("An import is already running".to_owned());
        };

        let chats_dir = source.join("chats");
        let chats = if !chats_dir.is_dir() {
            missing_part(&chats_dir)
        } else {
            let r = if dry_run {
                self.chats.import_dry_run(&chats_dir)
            } else {
                self.chats.import_from(&chats_dir)
            };
            match r {
                Ok(r) => chats_json(&chats_dir, &r),
                Err(e) => failed_part(&chats_dir, e.to_string()),
            }
        };

        let uploads_dir = source.join("uploads");
        let uploads = if !uploads_dir.is_dir() {
            missing_part(&uploads_dir)
        } else {
            let r = if dry_run {
                self.uploads.import_dry_run(&uploads_dir)
            } else {
                self.uploads.import_from(&uploads_dir)
            };
            match r {
                Ok(r) => uploads_json(&uploads_dir, &r),
                Err(e) => failed_part(&uploads_dir, e.to_string()),
            }
        };

        let settings = self.import_settings(&source.join("settings.json"), winner, dry_run);

        let count = |part: &Value, key: &str| part[key].as_array().map_or(0, Vec::len);
        let changed = settings["changes"].as_array().map_or(0, |l| {
            l.iter()
                .filter(|c| matches!(c["action"].as_str(), Some("import" | "use-local")))
                .count()
        });
        let report = json!({
            "source": source.display().to_string(),
            "dry_run": dry_run,
            "winner": winner.name(),
            "chats": chats,
            "uploads": uploads,
            "settings": settings,
            "totals": {
                "imported": count(&chats, "imported") + count(&uploads, "imported") + changed,
                "existing": count(&chats, "existing") + count(&uploads, "existing"),
                "damaged": count(&chats, "damaged") + count(&uploads, "damaged"),
            },
        });
        if let Some(log) = &self.log {
            log.info(
                "import",
                if dry_run {
                    "from LOCAL dry run"
                } else {
                    "from LOCAL run"
                },
                &[
                    ("source", crate::applog::path(&source)),
                    ("chats_imported", count(&chats, "imported").into()),
                    ("chats_existing", count(&chats, "existing").into()),
                    ("chats_damaged", count(&chats, "damaged").into()),
                    ("uploads_imported", count(&uploads, "imported").into()),
                    ("uploads_existing", count(&uploads, "existing").into()),
                    ("uploads_unsent", count(&uploads, "unsent").into()),
                    ("uploads_damaged", count(&uploads, "damaged").into()),
                    ("settings_changed", changed.into()),
                    ("winner", winner.name().into()),
                ],
            );
        }
        Ok(report)
    }

    fn import_settings(&self, file: &Path, winner: Winner, dry_run: bool) -> Value {
        let base = |found: bool, error: Option<String>, changes: Vec<Value>| {
            json!({
                "file": file.display().to_string(),
                "found": found,
                "error": error,
                "changes": changes,
                "written": false,
            })
        };
        // Security review 2026-12-09: a link is never followed.
        if fs::symlink_metadata(file).is_ok_and(|m| crate::win_fs::is_link(&m)) {
            return base(
                true,
                Some("is a link (shortcut), and links are never followed".to_owned()),
                Vec::new(),
            );
        }
        let bytes = match fs::read(file) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return base(false, None, Vec::new());
            }
            Err(e) => return base(true, Some(format!("could not be read ({e})")), Vec::new()),
        };
        let raw = match JsonValue::parse(&String::from_utf8_lossy(&bytes)) {
            Ok(JsonValue::Object(o)) => o,
            Ok(_) => {
                return base(
                    true,
                    Some("damaged: not a JSON object".to_owned()),
                    Vec::new(),
                );
            }
            Err(e) => {
                return base(
                    true,
                    Some(format!("damaged: not valid JSON ({e})")),
                    Vec::new(),
                );
            }
        };
        let here = match self.settings.get() {
            Ok(s) => s,
            Err(e) => {
                return base(
                    true,
                    Some(format!("this app's settings could not be read ({e})")),
                    Vec::new(),
                );
            }
        };
        let changes = plan_settings(&raw, &here, winner);
        let to_apply: Vec<&Change> = changes
            .iter()
            .filter(|c| matches!(c.action, "import" | "use-local"))
            .collect();
        let mut error = None;
        let mut written = false;
        if !dry_run && !to_apply.is_empty() {
            let result = self.settings.update(|s| {
                for c in &to_apply {
                    let Some(v) = c.value.clone() else { continue };
                    match &c.model {
                        Some(m) => {
                            s.per_model_mut().insert(m, v);
                        }
                        None => s.set(&c.key, v),
                    }
                }
            });
            match result {
                Ok(_) => written = true,
                Err(e) => error = Some(format!("could not be saved here ({e})")),
            }
        }
        let list: Vec<Value> = changes
            .iter()
            .map(|c| {
                json!({ "key": c.key, "label": c.label, "action": c.action, "detail": c.detail })
            })
            .collect();
        let mut out = base(true, error, list);
        out["written"] = json!(written);
        out
    }
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
