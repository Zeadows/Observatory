//! Settings > Usage, core side: disk space of what Observatory keeps and of the models, and
//! per-model token and time totals read from the statistics saved with every reply.
//!
//! LOCAL's Usage tab (`server/usage.js`) samples CPU, memory and GPU every 5 s and counts tokens
//! in memory since the app started. Observatory differs on purpose:
//! - CPU, memory and GPU live on the Monitor page already, so they are not repeated here.
//! - Token and time totals come from the `usage`/`stats` saved with each reply (and the token
//!   counts saved with each compaction summary) in the chat files, so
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

use crate::chat::context::SUMMARIES;
use crate::chat::service::round_usage::USAGE_KEY;
use crate::paths::{AppPaths, MODELS_FOLDER_KEY, ollama_models_default};
use crate::side_chat::service::SideChatService;
use observatory_chats::{
    BRANCHES, Chat, ChatError, JsonObject, JsonValue, MAX_CHAT_FILE_BYTES, Message, SettingsStore,
    is_valid_chat_id, now_iso, read_chat_file,
};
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
///
/// Review M1: a reply's tokens and times are the sum over every request it made (its `usage`),
/// also when it was stopped or failed after a request was answered. Replies saved before that
/// have only their last successful request (`stats`); they are counted from it and marked
/// `legacy`, so the page can say those totals may be low. Every version of a reply counts,
/// also the ones not shown (an earlier answer kept by Regenerate).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ModelUsage {
    pub model: String,
    /// Replies saved (finished, stopped or failed), all versions.
    pub replies: u64,
    /// Replies that finished normally.
    pub completed: u64,
    pub stopped: u64,
    pub failed: u64,
    /// Replies with Ollama's counts (any outcome).
    pub counted: u64,
    /// Of `counted`: replies saved before every request was recorded (last request only).
    pub legacy: u64,
    /// Of `replies`: versions not shown in the chat (kept by "Try again" or an edit).
    pub hidden: u64,
    /// Requests sent to Ollama for these replies (a reply with tools makes several), and for
    /// the summaries counted in `summaries`.
    pub requests: u64,
    /// Compaction summaries kept in the chats (Compact now and automatic compaction). Their
    /// request's tokens are in the totals; a summary that failed or was removed is not counted.
    pub summaries: u64,
    pub chats: u64,
    pub prompt_tokens: u64,
    pub output_tokens: u64,
    pub eval_ms: u64,
    /// Ollama's own time for the requests (loading, reading and writing).
    pub total_ms: u64,
    pub load_ms: u64,
    pub prompt_eval_ms: u64,
    /// Review (2026-12-17): requests Ollama answered whose count was not sent (often a
    /// stopped reply), so `prompt_tokens`, `output_tokens` and the times are incomplete, not
    /// zero for them. Each is counted separately.
    pub input_unmeasured: u64,
    pub output_unmeasured: u64,
    pub time_unmeasured: u64,
    /// Final review F9: requests Ollama answered that sent no writing time, so "Time writing"
    /// is incomplete for them (separate from `time_unmeasured`, Ollama's total).
    pub eval_unmeasured: u64,
    /// F9: requests that wrote tokens without a writing time of their own: the speed leaves
    /// them out instead of dividing their tokens by another request's time.
    pub speed_left_out: u64,
    /// F9: older replies (saved before speed samples were paired) whose requests' times can't
    /// be matched to their output: the speed is approximate when any are in it.
    pub speed_approximate: u64,
    /// Replies with no counts at all whose fate is unknown (saved before delivery was
    /// recorded). A reply refused before sending, or one Ollama never answered, isn't one.
    pub unmeasured_replies: u64,
    /// Replies with no counts that were tried but got no answer from Ollama (it timed out or
    /// the connection dropped first), so there are no counts to add.
    pub unanswered_replies: u64,
    /// Whole replies from Send to the end (tools included), over `elapsed_replies` of them;
    /// replies saved before this was recorded aren't in it.
    pub elapsed_ms: u64,
    pub elapsed_replies: u64,
    /// Output tokens per second of writing, over the requests that sent both numbers (F9:
    /// each request's output with its own writing time).
    pub tokens_per_sec: Option<f64>,
    pub first_at: Option<String>,
    pub last_at: Option<String>,
    #[serde(skip)]
    speed_tokens: u64,
    #[serde(skip)]
    speed_ms: u64,
}

/// Adds to a total without wrapping round: a saved file can hold any number.
fn add(total: &mut u64, more: u64) {
    *total = total.saturating_add(more);
}

impl ModelUsage {
    fn add(&mut self, other: &ModelUsage) {
        add(&mut self.replies, other.replies);
        add(&mut self.completed, other.completed);
        add(&mut self.stopped, other.stopped);
        add(&mut self.failed, other.failed);
        add(&mut self.counted, other.counted);
        add(&mut self.legacy, other.legacy);
        add(&mut self.hidden, other.hidden);
        add(&mut self.requests, other.requests);
        add(&mut self.summaries, other.summaries);
        add(&mut self.chats, other.chats);
        add(&mut self.prompt_tokens, other.prompt_tokens);
        add(&mut self.output_tokens, other.output_tokens);
        add(&mut self.eval_ms, other.eval_ms);
        add(&mut self.total_ms, other.total_ms);
        add(&mut self.load_ms, other.load_ms);
        add(&mut self.prompt_eval_ms, other.prompt_eval_ms);
        add(&mut self.input_unmeasured, other.input_unmeasured);
        add(&mut self.output_unmeasured, other.output_unmeasured);
        add(&mut self.time_unmeasured, other.time_unmeasured);
        add(&mut self.eval_unmeasured, other.eval_unmeasured);
        add(&mut self.speed_left_out, other.speed_left_out);
        add(&mut self.speed_approximate, other.speed_approximate);
        add(&mut self.unmeasured_replies, other.unmeasured_replies);
        add(&mut self.unanswered_replies, other.unanswered_replies);
        add(&mut self.elapsed_ms, other.elapsed_ms);
        add(&mut self.elapsed_replies, other.elapsed_replies);
        add(&mut self.speed_tokens, other.speed_tokens);
        add(&mut self.speed_ms, other.speed_ms);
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

    /// Adds one kept compaction summary: the request that wrote it and its token counts (only
    /// tokens are saved with a summary, so the times and the speed don't include it; the page
    /// says so from `summaries`). A missing count is not measured, not zero.
    fn add_summary(&mut self, compaction: &JsonObject, at: &str) {
        add(&mut self.summaries, 1);
        add(&mut self.requests, 1);
        self.seen_at(at);
        add(&mut self.prompt_tokens, stat(compaction, "promptTokens"));
        add(&mut self.output_tokens, stat(compaction, "outputTokens"));
        add(
            &mut self.input_unmeasured,
            u64::from(!has(compaction, "promptTokens")),
        );
        add(
            &mut self.output_unmeasured,
            u64::from(!has(compaction, "outputTokens")),
        );
    }

    fn finish(&mut self) {
        self.tokens_per_sec = (self.speed_ms > 0)
            .then(|| (self.speed_tokens as f64 / self.speed_ms as f64 * 10_000.0).round() / 10.0);
    }

    /// Adds one saved reply: its outcome first, then its counts.
    fn add_reply(&mut self, m: &Message, hidden: bool) {
        add(&mut self.replies, 1);
        add(&mut self.hidden, u64::from(hidden));
        self.seen_at(m.created_at());
        // A stop or failure is never a normal reply, even when a request before it succeeded.
        if m.stopped() {
            add(&mut self.stopped, 1);
        } else if m.error().is_some() {
            add(&mut self.failed, 1);
        } else {
            add(&mut self.completed, 1);
        }
        let usage = m.get(USAGE_KEY).and_then(JsonValue::as_object);
        let Some(counts) = usage.or(m.stats()) else {
            // No counts: nothing to add when nothing was sent (`requestAttempted: false` in
            // records saved before `delivery`) or Ollama never answered; unknown otherwise.
            let request = m.get("request").and_then(JsonValue::as_object);
            let delivery = request
                .and_then(|r| r.get("delivery"))
                .and_then(JsonValue::as_str);
            let attempted = request
                .and_then(|r| r.get("requestAttempted"))
                .and_then(JsonValue::as_bool);
            match (delivery, attempted) {
                (Some("notSent"), _) | (None, Some(false)) => {}
                (Some("unconfirmed"), _) => add(&mut self.unanswered_replies, 1),
                _ => add(&mut self.unmeasured_replies, 1),
            }
            return;
        };
        add(&mut self.counted, 1);
        let output = stat(counts, "outputTokens");
        let eval = stat(counts, "evalMs");
        if let Some(usage) = usage {
            let requests = stat(usage, "requests");
            add(&mut self.requests, requests);
            // Older `usage` objects: every request streamed, and `measured` covers both counts.
            let streamed = count_or(usage, "streamed", requests);
            let measured = count_or(usage, "measured", streamed);
            let missing = |key: &str| streamed.saturating_sub(count_or(usage, key, measured));
            add(&mut self.input_unmeasured, missing("inputMeasured"));
            add(&mut self.output_unmeasured, missing("outputMeasured"));
            add(&mut self.time_unmeasured, missing("timeMeasured"));
            // F9: writing time on its own; older objects only know Ollama's total.
            let no_writing_time = if has(usage, "evalMeasured") {
                streamed.saturating_sub(stat(usage, "evalMeasured"))
            } else {
                missing("timeMeasured")
            };
            add(&mut self.eval_unmeasured, no_writing_time);
            if has(usage, "decodeTokens") && has(usage, "decodeMs") {
                // Paired per request when it was saved.
                self.add_speed(stat(usage, "decodeTokens"), stat(usage, "decodeMs"));
                add(&mut self.speed_left_out, stat(usage, "decodeUnpaired"));
            } else if streamed <= 1 {
                // One request: its output and its writing time belong together.
                self.add_single_speed(output, eval);
            } else if output > 0 && eval > 0 {
                // Older, several requests: the totals can't be matched up request by request.
                self.add_speed(output, eval);
                add(&mut self.speed_approximate, 1);
            } else if output > 0 {
                add(&mut self.speed_left_out, streamed);
            }
            if has(usage, "elapsedMs") {
                add(&mut self.elapsed_ms, stat(usage, "elapsedMs"));
                add(&mut self.elapsed_replies, 1);
            }
        } else {
            add(&mut self.legacy, 1);
            add(&mut self.requests, 1);
            add(
                &mut self.input_unmeasured,
                u64::from(!has(counts, "promptTokens")),
            );
            add(
                &mut self.output_unmeasured,
                u64::from(!has(counts, "outputTokens")),
            );
            add(
                &mut self.time_unmeasured,
                u64::from(!has(counts, "totalMs")),
            );
            add(&mut self.eval_unmeasured, u64::from(!has(counts, "evalMs")));
            self.add_single_speed(output, eval);
        }
        add(&mut self.prompt_tokens, stat(counts, "promptTokens"));
        add(&mut self.output_tokens, output);
        add(&mut self.eval_ms, eval);
        add(&mut self.total_ms, stat(counts, "totalMs"));
        add(&mut self.load_ms, stat(counts, "loadMs"));
        add(&mut self.prompt_eval_ms, stat(counts, "promptEvalMs"));
    }

    /// One speed sample: output tokens over the writing time of the same requests.
    fn add_speed(&mut self, tokens: u64, ms: u64) {
        if tokens > 0 && ms > 0 {
            add(&mut self.speed_tokens, tokens);
            add(&mut self.speed_ms, ms);
        }
    }

    /// One request's output and writing time; tokens with no time are left out, and counted.
    fn add_single_speed(&mut self, output: u64, eval: u64) {
        if output > 0 && eval > 0 {
            self.add_speed(output, eval);
        } else if output > 0 {
            add(&mut self.speed_left_out, 1);
        }
    }
}

/// What reading the chat files found. When `complete` is false some files (or the whole
/// folder) could not be read and `problem` says what to do; the totals cover the rest.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Replies {
    pub folder: String,
    pub chat_files: u64,
    /// Files that are not a chat Observatory can read (bad JSON, unknown shape).
    pub damaged_files: u64,
    /// Files over the 32 MB limit for one chat; never read.
    pub too_large_files: u64,
    /// Files (or folder entries) Observatory was not allowed to read.
    pub unreadable_files: u64,
    pub complete: bool,
    pub problem: Option<String>,
    pub models: Vec<ModelUsage>,
    pub totals: ModelUsage,
}

/// Whether `key` holds a number (a count Ollama sent), zero included.
fn has(stats: &JsonObject, key: &str) -> bool {
    stats
        .get(key)
        .and_then(JsonValue::as_f64)
        .is_some_and(f64::is_finite)
}

/// `key`'s count, or `fallback` when it isn't saved.
fn count_or(stats: &JsonObject, key: &str, fallback: u64) -> u64 {
    if has(stats, key) {
        stat(stats, key)
    } else {
        fallback
    }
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

/// Every saved reply in `chat`: the active path, then the versions not shown.
fn replies_of(chat: &Chat) -> Vec<(Message, bool)> {
    let mut out: Vec<(Message, bool)> = chat
        .messages()
        .iter()
        .filter(|m| m.role() == "assistant")
        .map(|m| (m.clone(), false))
        .collect();
    if let Some(JsonValue::Array(list)) = chat.get(BRANCHES) {
        for entry in list {
            let Some(fields) = entry
                .as_object()
                .and_then(|o| o.get("message"))
                .and_then(JsonValue::as_object)
            else {
                continue;
            };
            let m = Message::from_object(fields.clone());
            if m.role() == "assistant" {
                out.push((m, true));
            }
        }
    }
    out
}

/// The totals of the model `named` (the chat's model when it names none); its chat count goes
/// up the first time this chat (`used`) meets it.
fn model_entry<'a>(
    by_model: &'a mut BTreeMap<String, ModelUsage>,
    used: &mut Vec<String>,
    chat: &Chat,
    named: &str,
) -> &'a mut ModelUsage {
    let model = if named.is_empty() {
        chat.model()
    } else {
        named
    };
    let model = if model.is_empty() {
        "(no model named)"
    } else {
        model
    };
    let first = !used.iter().any(|x| x == model);
    if first {
        used.push(model.to_owned());
    }
    let u = by_model
        .entry(model.to_owned())
        .or_insert_with(|| ModelUsage {
            model: model.to_owned(),
            ..ModelUsage::default()
        });
    u.chats += u64::from(first);
    u
}

/// The compaction summaries kept in `chat`: (model, its `compaction` record, created at).
/// Summaries written by hand or saved from a draft carry no `compaction` and are not counted.
fn summaries_of(chat: &Chat) -> Vec<(String, JsonObject, String)> {
    let Some(JsonValue::Array(list)) = chat.get(SUMMARIES) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(JsonValue::as_object)
        .filter_map(|o| {
            let compaction = o.get("compaction").and_then(JsonValue::as_object)?;
            let text = |k: &str| {
                o.get(k)
                    .and_then(JsonValue::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            Some((text("model"), compaction.clone(), text("createdAt")))
        })
        .collect()
}

/// Reads every chat file in `chats_dir` (with the store's size limit) and adds up its replies
/// per model.
pub fn read_replies(chats_dir: &Path) -> Replies {
    let mut out = Replies {
        folder: chats_dir.display().to_string(),
        complete: true,
        ..Replies::default()
    };
    let mut by_model: BTreeMap<String, ModelUsage> = BTreeMap::new();
    let entries = match fs::read_dir(chats_dir) {
        Ok(entries) => entries,
        // No chats folder yet: nothing saved, nothing missing. (Windows also answers "not found"
        // when a file stands where the folder should be, so look at the path itself.)
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && fs::symlink_metadata(chats_dir)
                    .is_err_and(|m| m.kind() == std::io::ErrorKind::NotFound) =>
        {
            return out;
        }
        Err(e) => {
            out.complete = false;
            out.problem = Some(format!(
                "Observatory couldn’t open the chats folder ({e}), so these totals are missing. Check that the folder exists and that your user account can open it, then choose Measure again."
            ));
            return out;
        }
    };
    let mut names: Vec<String> = Vec::new();
    // Counted directly: an entry that failed to list is unreadable but never a chat file, so
    // subtracting the skipped from the files could go below zero.
    let mut parsed: u64 = 0;
    for entry in entries {
        let Ok(entry) = entry else {
            out.unreadable_files += 1;
            continue;
        };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.strip_suffix(".json").is_some_and(is_valid_chat_id) {
            names.push(name);
        }
    }
    names.sort();
    for name in names {
        let path = chats_dir.join(&name);
        // As the chat list: a link or a folder with a chat's name is not a chat.
        match fs::symlink_metadata(&path) {
            Ok(meta) if !meta.is_file() || crate::win_fs::is_link(&meta) => continue,
            Ok(meta) if meta.len() > MAX_CHAT_FILE_BYTES => {
                out.chat_files += 1;
                out.too_large_files += 1;
                continue;
            }
            Ok(_) => {}
            Err(_) => {
                out.chat_files += 1;
                out.unreadable_files += 1;
                continue;
            }
        }
        out.chat_files += 1;
        let chat = match read_chat_file(&path) {
            Ok(Some(chat)) => chat,
            Ok(None) => {
                // Removed while Usage was reading.
                out.chat_files -= 1;
                continue;
            }
            Err(ChatError::Io { .. }) => {
                out.unreadable_files += 1;
                continue;
            }
            Err(ChatError::Damaged { reason, .. }) if reason.contains("MB limit") => {
                out.too_large_files += 1;
                continue;
            }
            Err(_) => {
                out.damaged_files += 1;
                continue;
            }
        };
        parsed += 1;
        let mut used: Vec<String> = Vec::new();
        for (m, hidden) in replies_of(&chat) {
            model_entry(&mut by_model, &mut used, &chat, m.model()).add_reply(&m, hidden);
        }
        // Review: a compaction summary is a request too, counted under the model that wrote it.
        for (model, compaction, at) in summaries_of(&chat) {
            model_entry(&mut by_model, &mut used, &chat, &model).add_summary(&compaction, &at);
        }
    }
    let skipped = out.damaged_files + out.too_large_files + out.unreadable_files;
    if skipped > 0 {
        out.complete = false;
        let mut parts = Vec::new();
        if out.damaged_files > 0 {
            parts.push(format!(
                "{} that Observatory couldn’t read as a chat (damaged)",
                out.damaged_files
            ));
        }
        if out.too_large_files > 0 {
            parts.push(format!(
                "{} over the {} MB limit for one chat",
                out.too_large_files,
                MAX_CHAT_FILE_BYTES / (1024 * 1024)
            ));
        }
        if out.unreadable_files > 0 {
            parts.push(format!(
                "{} that Observatory wasn’t allowed to read",
                out.unreadable_files
            ));
        }
        out.problem = Some(format!(
            "Some chat files were skipped ({}), so these totals are incomplete. Open the chats folder to check them, then choose Measure again.",
            parts.join(", ")
        ));
    }
    let mut models: Vec<ModelUsage> = by_model.into_values().collect();
    let mut totals = ModelUsage::default();
    for m in &mut models {
        m.finish();
        totals.add(m);
    }
    totals.chats = parsed;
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
                // M3: kept beside the chats and not in backups (Settings › Data lists them per folder).
                "checkpoints": measure(&self.paths.checkpoints),
                "vectors": measure(&self.paths.workspace_embeddings),
                // Only Linux keeps any (`dev/commands/sandbox/linux.rs`).
                "commandCaches": cfg!(target_os = "linux")
                    .then(|| measure(&self.paths.sandbox.join("c"))),
                "knowledge": measure(&self.paths.knowledge),
                "workflows": measure(&self.paths.workflows),
                "memory": measure(&self.paths.memory),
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
