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
//! - S3 (D11), smart import: each LOCAL chat is new (copied byte for byte), identical
//!   (skipped), has newer messages after an identical shared part (they are appended), has
//!   diverged (imported as a separate copy "… (from LOCAL)") or is damaged; see
//!   `smart_import.rs`. Appended chats and copies record `importedFrom` (LOCAL's id and the
//!   file's SHA-256) so a repeated import recognises them and creates nothing new. Attached files
//!   come with their chat (a copy gets copies of its files under new ids); sent files an earlier
//!   import missed come too. Never-sent files are not imported.
//! - Before an import writes anything: a free-space check, then an automatic backup of the
//!   current data (`backups/pre-import-<time>/`). A chat is imported whole or not at all (its
//!   files first, the chat file last), so cancelling (between chats) or a failure leaves only
//!   complete chats; progress events report each step.
//! - Settings: only keys LOCAL's file has, and only values this app would accept. A setting
//!   still at its default here takes LOCAL's value. A setting changed in both apps is a
//!   conflict: the owner chooses "Keep Observatory's" or "Use LOCAL's". Per-model settings are
//!   merged model by model the same way. When nothing would change the file is not written.
//! - Never imported (security review 2026-12-09): the mode (Developer mode is only ever
//!   switched on by the owner), a lookup limit outside 1–50, and (since S2b) any allowed
//!   folder: adding one is a permission raise that needs the owner's native confirmation, so
//!   the report lists LOCAL's folders to add in Settings › Developer (and why any could never
//!   be added). It also shows the start of LOCAL's custom instructions, so the owner sees what
//!   the model would be told. Saved permission rules are never imported.
//! - The log gets one line per run with counts and the folder, never any content.

use crate::applog::Logger;
use crate::chat::service::check_model_name;
use crate::data::backup::sha256_hex;
use crate::data::safety::Safety;
use crate::data::smart_import::{
    Action, attached_ids, classify, is_prefix_by, make_copy, provenance, provenance_value,
    rename_attachments,
};
use crate::data::usage::check_folder;
use crate::dev::policy::check_folder_to_allow;
use observatory_chats::{
    Chat, ChatStore, JsonObject, JsonValue, SETTINGS_KEYS, Settings, SettingsStore,
    UploadCandidate, UploadStore, is_upload_id, is_valid_chat_id, local_v1, new_chat_id, now_iso,
};
use observatory_ollama::filter_options;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// LOCAL's default data folder; defined with every other path in `paths.rs`.
pub use crate::paths::LOCAL_DEFAULT_DATA_DIR;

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

/// LOCAL's allowed folders are never imported (S2b review: adding a folder the model can read
/// is a raise, which needs the owner's native confirmation, and an import may only lower). The
/// report lists each one, checked by the same rules as a folder the owner adds
/// ([`check_folder_to_allow`]): the ones that pass to add in Settings › Developer, the others
/// with the reason they could never be added.
fn plan_folders(raw: &JsonValue, _here: &Settings, _winner: Winner) -> Change {
    let mut seen: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    for item in raw.as_array().map(Vec::as_slice).unwrap_or_default() {
        let Some(text) = item.as_str() else {
            lines.push("left out a value that is not text".to_owned());
            continue;
        };
        if seen.len() >= crate::dev::service::MAX_FOLDERS {
            lines.push(format!(
                "left out {text}: up to {} folders",
                crate::dev::service::MAX_FOLDERS
            ));
            continue;
        }
        match check_folder_to_allow(text) {
            Ok(real)
                if seen
                    .iter()
                    .any(|k| crate::dev::policy::same_folder_text(k, &real)) => {}
            Ok(real) => {
                lines.push(format!("allowed {real}"));
                seen.push(real);
            }
            Err(reason) => lines.push(format!("left out {text}: {reason}")),
        }
    }
    let detail = if lines.is_empty() {
        "LOCAL: none".to_owned()
    } else if seen.is_empty() {
        format!("LOCAL: {}", lines.join("; "))
    } else {
        format!(
            "Folders LOCAL allowed are not imported: add them in Settings › Developer if you want the model to read them (you'll be asked to confirm). LOCAL: {}",
            lines.join("; ")
        )
    };
    Change {
        key: "allowedFolders".to_owned(),
        label: label_of("allowedFolders").to_owned(),
        action: "skip",
        detail,
        value: None,
        model: None,
    }
}

fn missing_part(folder: &Path) -> Value {
    json!({ "folder": folder.display().to_string(), "found": false, "error": null })
}

fn failed_part(folder: &Path, error: String) -> Value {
    json!({ "folder": folder.display().to_string(), "found": true, "error": error })
}

/// A LOCAL chat file bigger than this counts as damaged (the store's own limit).
const MAX_CHAT_BYTES: u64 = observatory_chats::MAX_CHAT_FILE_BYTES;

/// Reads a file in LOCAL's folder: never through a link, never more than `max` bytes. The
/// file is opened read-only.
fn read_local(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    match fs::symlink_metadata(path) {
        Ok(m) if crate::win_fs::is_link(&m) => {
            return Err("it is a link (shortcut), and links are never followed".to_owned());
        }
        Ok(m) if !m.is_file() => return Err("it is not a file".to_owned()),
        Ok(_) => {}
        Err(e) => return Err(format!("could not be read ({e})")),
    }
    let file = fs::File::open(path).map_err(|e| format!("could not be read ({e})"))?;
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("could not be read ({e})"))?;
    if bytes.len() as u64 > max {
        return Err(format!(
            "it is over the {} MB limit for one chat",
            max / (1024 * 1024)
        ));
    }
    Ok(bytes)
}

/// One LOCAL chat, read and decided.
struct ChatUnit {
    file: String,
    id: String,
    title: String,
    action: Action,
    local: Option<Chat>,
    raw: Vec<u8>,
    fingerprint: String,
}

/// Everything an import would do, decided before anything is written.
struct Plan {
    chats_dir: PathBuf,
    chats_found: bool,
    chats_error: Option<String>,
    units: Vec<ChatUnit>,
    chats_ignored: Vec<String>,
    uploads_dir: PathBuf,
    uploads_found: bool,
    uploads_error: Option<String>,
    /// Every upload description in LOCAL's folder, checked (`Err`: why it can't come in).
    candidates: BTreeMap<String, Result<UploadCandidate, String>>,
    uploads_ignored: Vec<String>,
}

impl Plan {
    fn sent(&self) -> impl Iterator<Item = &UploadCandidate> {
        self.candidates
            .values()
            .filter_map(|c| c.as_ref().ok())
            .filter(|c| c.chat_id.is_some())
    }

    fn actionable(&self) -> impl Iterator<Item = &ChatUnit> {
        self.units
            .iter()
            .filter(|u| matches!(u.action, Action::New | Action::Append { .. } | Action::Copy))
    }
}

/// What a run did (a dry run fills it with what it would do).
#[derive(Default)]
struct Outcome {
    new: Vec<Value>,
    identical: Vec<Value>,
    appended: Vec<Value>,
    copies: Vec<Value>,
    damaged: Vec<Value>,
    uploads_imported: Vec<String>,
    uploads_existing: Vec<String>,
    upload_copies: Vec<Value>,
    upload_bytes: u64,
    /// Chats not imported because the import was cancelled first.
    not_done: usize,
    cancelled: bool,
    error: Option<String>,
}

fn files(list: &[Value]) -> Vec<Value> {
    list.iter().map(|v| v["file"].clone()).collect()
}

pub struct ImportService {
    data_dir: PathBuf,
    chats: Arc<ChatStore>,
    uploads: Arc<UploadStore>,
    settings: Arc<SettingsStore>,
    /// S3: the automatic backup before an import commits (always set in the app).
    safety: Option<Arc<Safety>>,
    busy: Mutex<()>,
    cancel: AtomicBool,
    log: Option<Arc<Logger>>,
}

/// Receives progress events while an import runs.
pub type Progress<'a> = &'a mut dyn FnMut(Value);

impl ImportService {
    /// An import service with its own store instances (tests). The app uses
    /// [`Self::with_stores`] so the chat service's locks are shared.
    pub fn new(data_dir: &Path, settings: Arc<SettingsStore>) -> Result<Self, String> {
        Ok(Self {
            data_dir: data_dir.to_owned(),
            chats: Arc::new(ChatStore::open(data_dir).map_err(|e| e.to_string())?),
            uploads: Arc::new(UploadStore::new(data_dir)),
            settings,
            safety: None,
            busy: Mutex::new(()),
            cancel: AtomicBool::new(false),
            log: None,
        })
    }

    /// Uses the app's shared chat and upload stores (review 02 R2).
    pub fn with_stores(mut self, chats: Arc<ChatStore>, uploads: Arc<UploadStore>) -> Self {
        self.chats = chats;
        self.uploads = uploads;
        self
    }

    /// Takes an automatic backup through `safety` before an import writes anything.
    pub fn with_safety(mut self, safety: Arc<Safety>) -> Self {
        self.safety = Some(safety);
        self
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

    /// A dry run: what an import would do, chat by chat and file by file. Writes nothing.
    pub fn preview(&self, path: &str, winner: Winner) -> Result<Value, String> {
        self.import(path, winner, true, &mut |_| {})
    }

    /// Imports chats, attached files and settings. Safe to repeat: a second run imports nothing.
    #[cfg(test)]
    pub fn run(&self, path: &str, winner: Winner) -> Result<Value, String> {
        self.import(path, winner, false, &mut |_| {})
    }

    /// [`Self::run`] with progress events: `{ type: "progress", phase, done, total }`.
    pub fn run_with(
        &self,
        path: &str,
        winner: Winner,
        progress: Progress<'_>,
    ) -> Result<Value, String> {
        self.import(path, winner, false, progress)
    }

    /// Asks a running import to stop after the chat it is on. `false` when none is running.
    pub fn cancel(&self) -> bool {
        let running = self.busy.try_lock().is_err();
        if running {
            self.cancel.store(true, Ordering::SeqCst);
        }
        running
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Our chats that an earlier import made as separate copies, by LOCAL's id.
    fn copies_by_source(&self) -> BTreeMap<String, Vec<Chat>> {
        let mut map: BTreeMap<String, Vec<Chat>> = BTreeMap::new();
        for id in self.chats.ids().unwrap_or_default() {
            if let Ok(Some(chat)) = self.chats.get(&id)
                && let Some((source, _)) = provenance(&chat)
                && source != id
            {
                map.entry(source).or_default().push(chat);
            }
        }
        map
    }

    fn plan(&self, source: &Path) -> Plan {
        let chats_dir = source.join("chats");
        let uploads_dir = source.join("uploads");
        let mut plan = Plan {
            chats_found: chats_dir.is_dir(),
            chats_error: None,
            units: Vec::new(),
            chats_ignored: Vec::new(),
            uploads_found: uploads_dir.is_dir(),
            uploads_error: None,
            candidates: BTreeMap::new(),
            uploads_ignored: Vec::new(),
            chats_dir,
            uploads_dir,
        };
        if plan.chats_found {
            match self.plan_chats(&plan.chats_dir) {
                Ok((units, ignored)) => {
                    plan.units = units;
                    plan.chats_ignored = ignored;
                }
                Err(e) => plan.chats_error = Some(e),
            }
        }
        if plan.uploads_found {
            match self.plan_uploads(&plan.uploads_dir) {
                Ok((candidates, ignored)) => {
                    plan.candidates = candidates;
                    plan.uploads_ignored = ignored;
                }
                Err(e) => plan.uploads_error = Some(e),
            }
        }
        plan
    }

    fn list_names(dir: &Path) -> Result<(Vec<String>, Vec<String>), String> {
        if fs::symlink_metadata(dir).is_ok_and(|m| crate::win_fs::is_link(&m)) {
            return Err(format!(
                "Could not read the folder to import from {}: it is a link (shortcut), and links are never followed",
                dir.display()
            ));
        }
        let entries = fs::read_dir(dir).map_err(|e| {
            format!(
                "Could not read the folder to import from {} ({e})",
                dir.display()
            )
        })?;
        let mut names = Vec::new();
        let mut odd = Vec::new();
        for entry in entries.flatten() {
            match entry.file_name().into_string() {
                Ok(n) => names.push(n),
                Err(n) => odd.push(n.to_string_lossy().into_owned()),
            }
        }
        names.sort();
        Ok((names, odd))
    }

    fn plan_chats(&self, dir: &Path) -> Result<(Vec<ChatUnit>, Vec<String>), String> {
        let (names, mut ignored) = Self::list_names(dir)?;
        let copies = self.copies_by_source();
        let mut units = Vec::new();
        for name in names {
            let Some(id) = name
                .strip_suffix(".json")
                .filter(|id| is_valid_chat_id(id))
                .map(str::to_owned)
            else {
                ignored.push(name);
                continue;
            };
            let damaged = |reason: String| ChatUnit {
                file: name.clone(),
                id: id.clone(),
                title: String::new(),
                action: Action::Damaged(reason),
                local: None,
                raw: Vec::new(),
                fingerprint: String::new(),
            };
            let raw = match read_local(&dir.join(&name), MAX_CHAT_BYTES) {
                Ok(b) => b,
                Err(reason) => {
                    units.push(damaged(reason));
                    continue;
                }
            };
            let local = match local_v1::decode_chat(&raw) {
                Ok(c) if c.id() == id => c,
                Ok(_) => {
                    units.push(damaged(
                        "the id inside does not match the file name".to_owned(),
                    ));
                    continue;
                }
                Err(reason) => {
                    units.push(damaged(reason));
                    continue;
                }
            };
            let fingerprint = format!("sha256:{}", sha256_hex(&raw));
            let action = match self.chats.get(&id) {
                Err(_) => Action::Damaged(
                    "Observatory's own copy of this chat can't be read; see Files that need attention"
                        .to_owned(),
                ),
                Ok(here) => classify(
                    &local,
                    here.as_ref(),
                    copies.get(&id).map(Vec::as_slice).unwrap_or_default(),
                    &fingerprint,
                ),
            };
            units.push(ChatUnit {
                file: name,
                title: local.title().to_owned(),
                id,
                action,
                local: Some(local),
                raw,
                fingerprint,
            });
        }
        Ok((units, ignored))
    }

    #[allow(clippy::type_complexity)]
    fn plan_uploads(
        &self,
        dir: &Path,
    ) -> Result<
        (
            BTreeMap<String, Result<UploadCandidate, String>>,
            Vec<String>,
        ),
        String,
    > {
        let (names, mut ignored) = Self::list_names(dir)?;
        let set: BTreeSet<&String> = names.iter().collect();
        let mut claimed = BTreeSet::new();
        let mut candidates = BTreeMap::new();
        for name in &names {
            let Some(id) = name.strip_suffix(".json").filter(|id| is_upload_id(id)) else {
                continue;
            };
            claimed.insert(name.clone());
            for ext in ["pdf", "png", "jpg", "txt"] {
                let data = format!("{id}.{ext}");
                if set.contains(&data) {
                    claimed.insert(data);
                }
            }
            candidates.insert(id.to_owned(), UploadStore::check_candidate(dir, id));
        }
        ignored.extend(names.into_iter().filter(|n| !claimed.contains(n)));
        Ok((candidates, ignored))
    }

    /// Imports upload `id` from LOCAL under its own id if it was sent and is not here yet.
    fn bring_upload(
        &self,
        plan: &Plan,
        id: &str,
        out: &mut Outcome,
        dry_run: bool,
    ) -> Result<(), String> {
        let Some(Ok(c)) = plan.candidates.get(id) else {
            return Ok(());
        };
        if c.chat_id.is_none()
            || self.uploads.has(id)
            || out.uploads_imported.iter().any(|x| x == id)
        {
            return Ok(());
        }
        if !dry_run {
            self.uploads
                .import_candidate(&plan.uploads_dir, c, None)
                .map_err(|e| e.to_string())?;
        }
        out.uploads_imported.push(id.to_owned());
        out.upload_bytes += c.size;
        Ok(())
    }

    /// Commits (or, in a dry run, only lists) one chat and the files it needs.
    fn do_unit(
        &self,
        plan: &Plan,
        unit: &ChatUnit,
        out: &mut Outcome,
        dry_run: bool,
    ) -> Result<(), String> {
        let Some(local) = &unit.local else {
            // Only a file that couldn't be read has no chat; it is reported and left alone.
            if let Action::Damaged(reason) = &unit.action {
                out.damaged
                    .push(json!({ "file": unit.file, "reason": reason }));
            }
            return Ok(());
        };
        let at = now_iso();
        match &unit.action {
            Action::New => {
                for id in attached_ids(local, 0) {
                    self.bring_upload(plan, &id, out, dry_run)?;
                }
                if !dry_run
                    && !self
                        .chats
                        .insert_new(&unit.id, &unit.raw)
                        .map_err(|e| e.to_string())?
                {
                    out.identical
                        .push(json!({ "file": unit.file, "title": unit.title,
                        "reason": "A chat with this id appeared here meanwhile: left alone" }));
                    return Ok(());
                }
                out.new
                    .push(json!({ "file": unit.file, "title": unit.title }));
            }
            Action::Append { target, from } => {
                let into_copy = target != &unit.id;
                let mut newer: Vec<_> = local.messages()[*from..].to_vec();
                // Files sent in the new messages. Into a copy they come as the copy's own
                // files (new ids), as when the copy was made, so deleting either chat never
                // takes the other's files.
                let mut fresh_files = Vec::new();
                if into_copy {
                    let mut renamed = Vec::new();
                    for old in attached_ids(local, *from) {
                        if let Some(Ok(c)) = plan.candidates.get(&old) {
                            let fresh = new_chat_id();
                            if !dry_run {
                                self.uploads
                                    .import_candidate(&plan.uploads_dir, c, Some((&fresh, target)))
                                    .map_err(|e| e.to_string())?;
                            }
                            out.upload_copies.push(json!({ "id": old, "as": fresh }));
                            out.upload_bytes += c.size;
                            renamed.push((old, fresh.clone()));
                            fresh_files.push(fresh);
                        }
                    }
                    rename_attachments(&mut newer, &renamed);
                } else {
                    for id in attached_ids(local, *from) {
                        self.bring_upload(plan, &id, out, dry_run)?;
                    }
                }
                let added = newer.len();
                if !dry_run {
                    let mut changed_meanwhile = false;
                    let prefix: Vec<_> = local.messages()[..*from].to_vec();
                    let provenance = provenance_value(&unit.id, &unit.fingerprint, &at);
                    self.chats
                        .update(target, |c| {
                            // Checked again under the chat's lock: the shared part must still be
                            // identical, or nothing is added.
                            if c.messages().len() != prefix.len()
                                || !is_prefix_by(c.messages(), &prefix, into_copy)
                            {
                                changed_meanwhile = true;
                                return false;
                            }
                            c.messages_mut().extend(newer);
                            c.set("importedFrom", provenance);
                            true
                        })
                        .map_err(|e| e.to_string())?;
                    if changed_meanwhile {
                        // The copy's new files are not attached to anything: take them out again.
                        for id in &fresh_files {
                            let _ = self.uploads.delete(id);
                        }
                        out.damaged.push(json!({ "file": unit.file,
                            "reason": "The chat here changed while importing; nothing was added. Import again to check it." }));
                        return Ok(());
                    }
                }
                out.appended.push(
                    json!({ "file": unit.file, "title": unit.title, "messages": added,
                    "into": target, "copy": target != &unit.id }),
                );
            }
            Action::Copy => {
                let new_id = loop {
                    let id = new_chat_id();
                    if self.chats.get(&id).ok().flatten().is_none() {
                        break id;
                    }
                };
                // The copy is built first, so nothing is written if it can't be.
                let mut files = Vec::new();
                for old in attached_ids(local, 0) {
                    if let Some(Ok(c)) = plan.candidates.get(&old) {
                        files.push((old, new_chat_id(), c));
                    }
                }
                let renamed: Vec<(String, String)> = files
                    .iter()
                    .map(|(old, fresh, _)| (old.clone(), fresh.clone()))
                    .collect();
                let copy = make_copy(local, &new_id, &renamed, &unit.fingerprint, &at)?;
                for (old, fresh, c) in &files {
                    if !dry_run {
                        self.uploads
                            .import_candidate(&plan.uploads_dir, c, Some((fresh, &new_id)))
                            .map_err(|e| e.to_string())?;
                    }
                    out.upload_copies.push(json!({ "id": old, "as": fresh }));
                    out.upload_bytes += c.size;
                }
                if !dry_run {
                    self.chats
                        .insert_new(&new_id, copy.to_json_string().as_bytes())
                        .map_err(|e| e.to_string())?;
                }
                out.copies.push(
                    json!({ "file": unit.file, "title": unit.title, "as": copy.title(),
                    "id": if dry_run { Value::Null } else { json!(new_id) } }),
                );
            }
            Action::Identical(reason) => {
                out.identical
                    .push(json!({ "file": unit.file, "title": unit.title, "reason": reason }));
            }
            Action::Damaged(reason) => {
                out.damaged
                    .push(json!({ "file": unit.file, "reason": reason }));
            }
        }
        Ok(())
    }

    /// Bytes an import would write (chats, files and copies of files), before backing up.
    fn bytes_to_write(plan: &Plan) -> u64 {
        let chats: u64 = plan.actionable().map(|u| u.raw.len() as u64).sum();
        let uploads: u64 = plan.sent().map(|c| c.size).sum();
        chats + uploads * 2
    }

    fn import(
        &self,
        path: &str,
        winner: Winner,
        dry_run: bool,
        progress: Progress<'_>,
    ) -> Result<Value, String> {
        let source = self.source(path)?;
        let Ok(_busy) = self.busy.try_lock() else {
            return Err("An import is already running".to_owned());
        };
        self.cancel.store(false, Ordering::SeqCst);
        let plan = self.plan(&source);
        let settings_file = source.join("settings.json");
        let mut backup_name = Value::Null;
        if !dry_run {
            let settings_preview = self.import_settings(&settings_file, winner, true);
            let settings_work = settings_preview["changes"].as_array().is_some_and(|l| {
                l.iter()
                    .any(|c| matches!(c["action"].as_str(), Some("import" | "use-local")))
            });
            let uploads_work = plan.sent().any(|c| !self.uploads.has(&c.id));
            if plan.actionable().next().is_some() || uploads_work || settings_work {
                let current: u64 = crate::data::layout::collect(&self.data_dir)
                    .map(|c| c.files.iter().map(|f| f.bytes).sum())
                    .unwrap_or(0);
                let need = Self::bytes_to_write(&plan)
                    + if self.safety.is_some() { current } else { 0 }
                    + crate::data::backup::SPACE_MARGIN;
                if let Some(free) = crate::win_fs::free_space(&self.data_dir)
                    && free < need
                {
                    return Err(format!(
                        "There is not enough free space to import: it needs about {} (the import, plus a backup of your current data first) and {} is free. Nothing was changed.",
                        crate::data::backup::human_bytes(need),
                        crate::data::backup::human_bytes(free)
                    ));
                }
                if let Some(safety) = &self.safety {
                    progress(
                        json!({ "type": "progress", "phase": "backup", "done": 0, "total": 1 }),
                    );
                    let written = safety.backup_before_import().map_err(|e| {
                        format!("Observatory backs up your data before an import, and the backup failed: {e} Nothing was imported.")
                    })?;
                    backup_name = json!(written.name);
                }
            }
        }

        let mut out = Outcome::default();
        let total = plan.units.len() + plan.sent().count();
        let mut done = 0;
        for unit in &plan.units {
            if !dry_run && self.cancelled() {
                out.cancelled = true;
                out.not_done += 1;
                continue;
            }
            if out.error.is_some() {
                out.not_done += 1;
                continue;
            }
            if let Err(e) = self.do_unit(&plan, unit, &mut out, dry_run) {
                out.error = Some(format!("{}: {e}", unit.file));
                out.not_done += 1;
            }
            done += 1;
            if !dry_run {
                progress(
                    json!({ "type": "progress", "phase": "chats", "done": done, "total": total }),
                );
            }
        }
        // Then every other sent file that is not here yet (one an earlier import missed).
        let mut unsent = Vec::new();
        let mut upload_damaged = Vec::new();
        for (id, c) in &plan.candidates {
            match c {
                Err(reason) => {
                    upload_damaged.push(json!({ "file": format!("{id}.json"), "reason": reason }))
                }
                Ok(c) if c.chat_id.is_none() => unsent.push(id.clone()),
                Ok(_) => {
                    if out.cancelled || out.error.is_some() || (!dry_run && self.cancelled()) {
                        out.cancelled |= !dry_run && self.cancelled();
                        continue;
                    }
                    let before = out.uploads_imported.len();
                    if let Err(e) = self.bring_upload(&plan, id, &mut out, dry_run) {
                        out.error = Some(format!("{id}: {e}"));
                        continue;
                    }
                    if out.uploads_imported.len() == before
                        && !out.uploads_imported.iter().any(|x| x == id)
                    {
                        out.uploads_existing.push(id.clone());
                    }
                    done += 1;
                    if !dry_run {
                        progress(
                            json!({ "type": "progress", "phase": "uploads", "done": done, "total": total }),
                        );
                    }
                }
            }
        }
        let settings = if out.cancelled || out.error.is_some() {
            let mut s = self.import_settings(&settings_file, winner, true);
            s["written"] = json!(false);
            s["skipped"] = json!(if out.cancelled {
                "The import was cancelled before the settings."
            } else {
                "The import stopped before the settings."
            });
            s
        } else {
            if !dry_run {
                progress(
                    json!({ "type": "progress", "phase": "settings", "done": total, "total": total }),
                );
            }
            self.import_settings(&settings_file, winner, dry_run)
        };

        let imported_files: Vec<Value> = [&out.new, &out.appended, &out.copies]
            .into_iter()
            .flat_map(|l| files(l))
            .collect();
        let chats = if !plan.chats_found {
            missing_part(&plan.chats_dir)
        } else if let Some(e) = &plan.chats_error {
            failed_part(&plan.chats_dir, e.clone())
        } else {
            json!({
                "folder": plan.chats_dir.display().to_string(),
                "found": true,
                "error": out.error,
                "new": out.new,
                "identical": out.identical,
                "appended": out.appended,
                "copies": out.copies,
                "damaged": out.damaged,
                "ignored": plan.chats_ignored,
                "imported": imported_files,
                "existing": files(&out.identical),
                "notDone": out.not_done,
            })
        };
        let uploads = if !plan.uploads_found {
            missing_part(&plan.uploads_dir)
        } else if let Some(e) = &plan.uploads_error {
            failed_part(&plan.uploads_dir, e.clone())
        } else {
            json!({
                "folder": plan.uploads_dir.display().to_string(),
                "found": true,
                "error": null,
                "imported": out.uploads_imported,
                "existing": out.uploads_existing,
                "copies": out.upload_copies,
                "unsent": unsent,
                "damaged": upload_damaged,
                "ignored": plan.uploads_ignored,
                "bytes": out.upload_bytes,
            })
        };
        let count = |part: &Value, key: &str| part[key].as_array().map_or(0, Vec::len);
        let changed = settings["changes"].as_array().map_or(0, |l| {
            l.iter()
                .filter(|c| matches!(c["action"].as_str(), Some("import" | "use-local")))
                .count()
        });
        let changed = if settings["written"] == true || dry_run {
            changed
        } else {
            0
        };
        let report = json!({
            "source": source.display().to_string(),
            "dry_run": dry_run,
            "winner": winner.name(),
            "cancelled": out.cancelled,
            "backup": backup_name,
            "chats": chats,
            "uploads": uploads,
            "settings": settings,
            "totals": {
                "imported": count(&chats, "imported") + count(&uploads, "imported") + count(&uploads, "copies") + changed,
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
                    ("chats_new", count(&chats, "new").into()),
                    ("chats_appended", count(&chats, "appended").into()),
                    ("chats_copies", count(&chats, "copies").into()),
                    ("chats_not_done", out.not_done.into()),
                    ("uploads_imported", count(&uploads, "imported").into()),
                    ("uploads_existing", count(&uploads, "existing").into()),
                    ("uploads_unsent", count(&uploads, "unsent").into()),
                    ("uploads_damaged", count(&uploads, "damaged").into()),
                    ("uploads_copies", count(&uploads, "copies").into()),
                    ("settings_changed", changed.into()),
                    ("winner", winner.name().into()),
                    ("cancelled", out.cancelled.into()),
                    ("backup", backup_name.as_str().unwrap_or("-").into()),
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
