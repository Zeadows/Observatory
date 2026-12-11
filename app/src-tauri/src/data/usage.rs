//! Settings > Usage, core side: disk space of what Observatory keeps and of the models, and
//! per-model token and time totals read from the statistics saved with every reply.
//!
//! LOCAL's Usage tab (`server/usage.js`) samples CPU, memory and GPU every 5 s and counts tokens
//! in memory since the app started. Observatory differs on purpose:
//! - CPU, memory and GPU live on the Monitor page already, so they are not repeated here.
//! - Token and time totals come from the `stats` saved with each reply in the chat files, so
//!   they cover every saved chat (also chats that were once imported), not just this session. Side
//!   chat replies are never saved; they are counted in memory since the app started and shown
//!   apart (see `side_chat/service.rs`).
//! - The models folder is Ollama's default (`<home>\.ollama\models`) unless the owner names
//!   another. LOCAL reads `OLLAMA_MODELS` from the registry; Observatory never reads
//!   environment variables (VISION principle 5), so a moved folder has to be named once. The
//!   chosen folder is kept in `settings.json` (`modelsFolder`, see `paths.rs`).
//!
//! As LOCAL: folders are measured on request, off the UI thread, and the result is kept for
//! 60 seconds; "Measure again" (`fresh`) measures at once. Every number carries where it came
//! from (folder paths, how many chat files were read, how many were damaged).

use crate::paths::{AppPaths, MODELS_FOLDER_KEY, ollama_models_default};
use crate::side_chat::service::SideChatService;
use observatory_chats::{Chat, JsonObject, JsonValue, SettingsStore, is_valid_chat_id, now_iso};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// LOCAL's disk cache: 60 seconds.
pub const CACHE_FOR: Duration = Duration::from_secs(60);
/// The longest folder path accepted from the page.
pub const MAX_PATH_CHARS: usize = 1000;

/// One measured folder.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Folder {
    pub path: String,
    pub exists: bool,
    pub bytes: u64,
    pub files: u64,
}

/// Sizes every file under `dir` (symbolic links and junctions are not followed).
pub fn measure(dir: &Path) -> Folder {
    let mut folder = Folder {
        path: dir.display().to_string(),
        exists: dir.is_dir(),
        ..Folder::default()
    };
    let mut stack = vec![dir.to_owned()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.is_file() {
                folder.bytes += meta.len();
                folder.files += 1;
            }
        }
    }
    folder
}

/// Totals for one model, from its saved replies.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ModelUsage {
    pub model: String,
    /// Replies saved (finished, stopped or failed).
    pub replies: u64,
    /// Replies with Ollama's statistics (finished ones).
    pub counted: u64,
    pub stopped: u64,
    pub failed: u64,
    pub chats: u64,
    pub prompt_tokens: u64,
    pub output_tokens: u64,
    pub eval_ms: u64,
    pub total_ms: u64,
    pub load_ms: u64,
    pub prompt_eval_ms: u64,
    /// Output tokens per second of writing, over the replies that have both numbers.
    pub tokens_per_sec: Option<f64>,
    pub first_at: Option<String>,
    pub last_at: Option<String>,
    #[serde(skip)]
    speed_tokens: u64,
    #[serde(skip)]
    speed_ms: u64,
}

impl ModelUsage {
    fn add(&mut self, other: &ModelUsage) {
        self.replies += other.replies;
        self.counted += other.counted;
        self.stopped += other.stopped;
        self.failed += other.failed;
        self.chats += other.chats;
        self.prompt_tokens += other.prompt_tokens;
        self.output_tokens += other.output_tokens;
        self.eval_ms += other.eval_ms;
        self.total_ms += other.total_ms;
        self.load_ms += other.load_ms;
        self.prompt_eval_ms += other.prompt_eval_ms;
        self.speed_tokens += other.speed_tokens;
        self.speed_ms += other.speed_ms;
        for at in [&other.first_at, &other.last_at].into_iter().flatten() {
            self.seen_at(at);
        }
    }

    fn seen_at(&mut self, at: &str) {
        if at.is_empty() {
            return;
        }
        if self.first_at.as_deref().is_none_or(|f| at < f) {
            self.first_at = Some(at.to_owned());
        }
        if self.last_at.as_deref().is_none_or(|l| at > l) {
            self.last_at = Some(at.to_owned());
        }
    }

    fn finish(&mut self) {
        self.tokens_per_sec = (self.speed_ms > 0)
            .then(|| (self.speed_tokens as f64 / self.speed_ms as f64 * 10_000.0).round() / 10.0);
    }
}

/// What reading the chat files found.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Replies {
    pub folder: String,
    pub chat_files: u64,
    pub damaged_files: u64,
    pub models: Vec<ModelUsage>,
    pub totals: ModelUsage,
}

fn stat(stats: &JsonObject, key: &str) -> u64 {
    stats.get(key).and_then(JsonValue::as_f64).map_or(0, |n| {
        if n.is_finite() && n > 0.0 {
            n.round() as u64
        } else {
            0
        }
    })
}

/// Reads every chat file in `chats_dir` and adds up its replies per model.
pub fn read_replies(chats_dir: &Path) -> Replies {
    let mut out = Replies {
        folder: chats_dir.display().to_string(),
        ..Replies::default()
    };
    let mut by_model: BTreeMap<String, ModelUsage> = BTreeMap::new();
    let Ok(entries) = fs::read_dir(chats_dir) else {
        return out;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.strip_suffix(".json").is_some_and(is_valid_chat_id))
        .collect();
    names.sort();
    for name in names {
        out.chat_files += 1;
        let chat = fs::read(chats_dir.join(&name))
            .ok()
            .and_then(|b| Chat::parse(&String::from_utf8_lossy(&b)).ok());
        let Some(chat) = chat else {
            out.damaged_files += 1;
            continue;
        };
        let mut used: Vec<String> = Vec::new();
        for m in chat.messages().iter().filter(|m| m.role() == "assistant") {
            let model = if m.model().is_empty() {
                chat.model()
            } else {
                m.model()
            };
            let model = if model.is_empty() {
                "(no model named)"
            } else {
                model
            };
            let u = by_model
                .entry(model.to_owned())
                .or_insert_with(|| ModelUsage {
                    model: model.to_owned(),
                    ..ModelUsage::default()
                });
            if !used.iter().any(|x| x == model) {
                used.push(model.to_owned());
                u.chats += 1;
            }
            u.replies += 1;
            u.seen_at(m.created_at());
            match m.stats() {
                Some(stats) => {
                    u.counted += 1;
                    let output = stat(stats, "outputTokens");
                    let eval = stat(stats, "evalMs");
                    u.prompt_tokens += stat(stats, "promptTokens");
                    u.output_tokens += output;
                    u.eval_ms += eval;
                    u.total_ms += stat(stats, "totalMs");
                    u.load_ms += stat(stats, "loadMs");
                    u.prompt_eval_ms += stat(stats, "promptEvalMs");
                    if output > 0 && eval > 0 {
                        u.speed_tokens += output;
                        u.speed_ms += eval;
                    }
                }
                None if m.stopped() => u.stopped += 1,
                None if m.error().is_some() => u.failed += 1,
                None => {}
            }
        }
    }
    let mut models: Vec<ModelUsage> = by_model.into_values().collect();
    let mut totals = ModelUsage::default();
    for m in &mut models {
        m.finish();
        totals.add(m);
    }
    totals.chats = out.chat_files - out.damaged_files;
    totals.finish();
    models.sort_by(|a, b| {
        b.output_tokens
            .cmp(&a.output_tokens)
            .then(b.replies.cmp(&a.replies))
            .then(a.model.cmp(&b.model))
    });
    out.models = models;
    out.totals = totals;
    out
}

/// Why a typed network folder is refused (review 07 G4).
pub const NETWORK_FOLDER: &str = "Network folders can’t be used here: Windows would connect to that computer and sign in to it. Use a folder on this PC.";

/// A folder path typed by the owner (the Usage models folder and the old import folder setting):
/// absolute, not too long, no NUL, and on this PC. `example` is shown when the path is not a
/// full one.
///
/// Review 07 G4: a UNC path (`\\server\share`, `//server/share`), a device or verbatim path
/// (`\\?\UNC\…`, `\\?\C:\…`, `\\.\…`) or a drive letter mapped to a network share is refused
/// before anything touches it, because the first access makes Windows connect to that host and
/// offer the owner's credentials (NTLM). Same rule as allowed folders (`dev/policy.rs`).
pub fn check_folder(text: &str, example: &str) -> Result<PathBuf, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Type a folder path".to_owned());
    }
    if text.chars().count() > MAX_PATH_CHARS || text.contains('\0') {
        return Err("That folder path is not valid".to_owned());
    }
    if crate::dev::policy::is_unc_like(text) {
        return Err(NETWORK_FOLDER.to_owned());
    }
    let path = PathBuf::from(text);
    if !path.is_absolute() {
        return Err(format!("Use a full folder path, such as {example}"));
    }
    if crate::win_fs::is_network_drive(&path) {
        return Err(NETWORK_FOLDER.to_owned());
    }
    Ok(path)
}

struct Cached {
    at: Instant,
    measured_at: String,
    models_dir: PathBuf,
    value: Value,
}

pub struct UsageService {
    paths: AppPaths,
    log_dir: PathBuf,
    default_models_dir: Option<PathBuf>,
    side: Option<Arc<SideChatService>>,
    settings: Option<Arc<SettingsStore>>,
    cache: Mutex<Option<Cached>>,
    /// S3: folders the owner chose this session (backups, exports), which Open folder may show.
    chosen: Option<Arc<crate::data::picker::ChosenFolders>>,
}

impl UsageService {
    /// `paths` are the app's folders (chats, uploads, settings); `log_dir` the folder the log
    /// really uses (normally `paths.logs`, a temporary one when that could not be used);
    /// `home` is the user's profile folder (for Ollama's default models folder).
    pub fn new(paths: &AppPaths, log_dir: &Path, home: Option<PathBuf>) -> Self {
        Self {
            paths: paths.clone(),
            log_dir: log_dir.to_owned(),
            default_models_dir: home.as_deref().map(ollama_models_default),
            side: None,
            settings: None,
            cache: Mutex::new(None),
            chosen: None,
        }
    }

    /// Folders chosen in the folder dialog this session can be opened too.
    pub fn with_chosen(mut self, chosen: Arc<crate::data::picker::ChosenFolders>) -> Self {
        self.chosen = Some(chosen);
        self
    }

    /// The models folder the owner chose is read from these settings ([`Self::usage_saved`]).
    pub fn with_settings(mut self, settings: Arc<SettingsStore>) -> Self {
        self.settings = Some(settings);
        self
    }

    /// The models folder saved in the settings, if the owner chose one.
    pub fn saved_models_dir(&self) -> Option<String> {
        let settings = self.settings.as_ref()?.get().ok()?;
        let dir = crate::settings::service::folder_setting(&settings, MODELS_FOLDER_KEY);
        (!dir.is_empty()).then_some(dir)
    }

    /// [`Self::usage`] for the models folder saved in the settings (Ollama's default when none).
    pub fn usage_saved(&self, fresh: bool) -> Result<Value, String> {
        self.usage(fresh, self.saved_models_dir().as_deref())
    }

    /// Side chat counts (in memory) are shown too.
    pub fn with_side(mut self, side: Arc<SideChatService>) -> Self {
        self.side = Some(side);
        self
    }

    /// The folders "Open folder" may show (see `data/folders.rs`): the data folder, the log
    /// folder, Ollama's default models folder and the models folder last measured here.
    pub fn open_roots(&self) -> Vec<PathBuf> {
        let mut roots = vec![self.paths.data.clone(), self.log_dir.clone()];
        roots.extend(self.default_models_dir.clone());
        if let Some(chosen) = &self.chosen {
            roots.extend(chosen.all());
        }
        let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(c) = cache
            .as_ref()
            .filter(|c| !c.models_dir.as_os_str().is_empty())
        {
            roots.push(c.models_dir.clone());
        }
        roots
    }

    fn measure_all(&self, models_dir: &Path, chosen: bool) -> Value {
        let settings = &self.paths.settings;
        let settings_size = fs::metadata(settings).ok().filter(fs::Metadata::is_file);
        json!({
            "folders": {
                "chats": measure(&self.paths.chats),
                "uploads": measure(&self.paths.uploads),
                "logs": measure(&self.log_dir),
                "models": measure(models_dir),
            },
            "models_dir_source": if chosen { "chosen" } else { "default" },
            "models_dir_default": self.default_models_dir.as_ref().map(|p| p.display().to_string()),
            "settings_file": {
                "path": settings.display().to_string(),
                "exists": settings_size.is_some(),
                "bytes": settings_size.map_or(0, |m| m.len()),
            },
            "replies": read_replies(&self.paths.chats),
        })
    }

    /// The Usage page's numbers. `fresh` measures again even when the last result is under a
    /// minute old; `models_dir` is the owner's models folder (`None`: Ollama's default).
    pub fn usage(&self, fresh: bool, models_dir: Option<&str>) -> Result<Value, String> {
        let chosen = models_dir
            .map(|d| check_folder(d, crate::paths::MODELS_FOLDER_EXAMPLE))
            .transpose()?;
        let dir = match (&chosen, &self.default_models_dir) {
            (Some(d), _) => d.clone(),
            (None, Some(d)) => d.clone(),
            (None, None) => PathBuf::new(),
        };
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let reuse = !fresh
            && cache
                .as_ref()
                .is_some_and(|c| c.models_dir == dir && c.at.elapsed() < CACHE_FOR);
        if !reuse {
            *cache = Some(Cached {
                at: Instant::now(),
                measured_at: now_iso(),
                models_dir: dir.clone(),
                value: self.measure_all(&dir, chosen.is_some()),
            });
        }
        let c = cache.as_ref().expect("just filled");
        let mut value = c.value.clone();
        value["measured_at"] = json!(c.measured_at);
        value["from_cache"] = json!(reuse);
        value["age_seconds"] = json!(c.at.elapsed().as_secs());
        value["cache_seconds"] = json!(CACHE_FOR.as_secs());
        // Side chat counts are live, never cached.
        value["side"] = match &self.side {
            Some(side) => {
                let (since, tally) = side.tally();
                let models: Vec<Value> = tally
                    .into_iter()
                    .map(|(model, t)| {
                        let mut v = serde_json::to_value(t).unwrap_or(Value::Null);
                        v["model"] = json!(model);
                        v
                    })
                    .collect();
                json!({ "since": since, "models": models })
            }
            None => Value::Null,
        };
        Ok(value)
    }
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
