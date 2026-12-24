//! The four read-only tools the model gets in Developer mode, ported from LOCAL's
//! `server/devtools/tools.js`. Each one only reads, only inside the allowed folders
//! ([`crate::dev::policy`]), skips links and secrets, and returns short text (the model's memory
//! is small). Nothing can write, move, delete, run or go online.
//!
//! Differences from LOCAL (all refuse more, none allow more):
//! - `read_file` refuses PDFs: Observatory reads PDF text only in the page (pdf.js), so a
//!   lookup cannot. The owner can attach the PDF from the folder instead.
//! - hidden and system items and cloud placeholders are skipped like links and secrets, and
//!   files with more than one hard link are not read or searched (a hard link can be the same
//!   file as one outside the folder).
//! - Names are sorted without case, then by case (Node uses the system locale).
//!
//! Review 2026-12-09 (03 F6, R8): nothing here opens or reads a path by name after the policy
//! check. Each file or folder is opened once ([`open_allowed`], [`open_exact`]), the open
//! handle is checked (final path, attributes, link count) and the read or the folder listing
//! goes through that same handle. A test (`dev_reads_only_through_checked_handles`) keeps it so.

use crate::chat::service::js_len;
use crate::dev::policy::{
    NOISE_DIRS, OpenFail, Refused, is_secret_name, open_allowed, open_exact, resolve_allowed,
};
use crate::win_fs::{self, DirEntryInfo};
use observatory_chats::{Format, JsonObject, JsonValue, decode_text, detect_format};
use observatory_ollama::CancelToken;
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const TOOL_NAMES: [&str; 4] = ["list_folder", "read_file", "search_text", "find_files"];

const READ_MAX_CHARS: usize = 6000;
const READ_MAX_BYTES: u64 = 5 * 1024 * 1024;
const SEARCH_MAX_FILE_BYTES: u64 = 1024 * 1024;
const WALK_MAX_FILES: usize = 4000;
const WALK_MAX_TIME: Duration = Duration::from_millis(8000);
const LIST_MAX: usize = 200;
const SEARCH_MAX_HITS: usize = 40;
const FIND_MAX_HITS: usize = 100;

/// LOCAL's `TOOL_DEFINITIONS`, as offered to Ollama.
pub fn tool_definitions() -> Vec<Value> {
    let function = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "type": "function",
            "function": {
                "name": name,
                "description": description,
                "parameters": { "type": "object", "properties": properties, "required": required },
            },
        })
    };
    vec![
        // H1: each description says what the tool is for and what comes back, briefly.
        function(
            "list_folder",
            "List immediate files and subfolders. \".\" is the allowed folder root.",
            json!({ "path": { "type": "string", "description": "Folder path (full, or relative to an allowed folder)" } }),
            &["path"],
        ),
        function(
            "read_file",
            "Read about 6,000 characters of a text or code file from start_line.",
            json!({
                "path": { "type": "string", "description": "File path (full, or relative to an allowed folder)" },
                "start_line": { "type": "integer", "description": "First line to read (1 = start). Optional." },
            }),
            &["path"],
        ),
        function(
            "search_text",
            "Find definitions or uses by text (case insensitive). Returns path:line: text.",
            json!({
                "query": { "type": "string", "description": "Text to look for" },
                "path": { "type": "string", "description": "Defaults to all allowed folders." },
            }),
            &["query"],
        ),
        function(
            "find_files",
            "Return full paths matching a partial file name or a * or ? pattern.",
            json!({
                "pattern": { "type": "string", "description": "Part of a file name, or a pattern like *.js" },
                "path": { "type": "string", "description": "Defaults to all allowed folders." },
            }),
            &["pattern"],
        ),
    ]
}

/// JavaScript's `s.slice(0, max)` in UTF-16 units (a cut surrogate pair is dropped whole).
pub fn js_slice(s: &str, max: usize) -> String {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > max {
            return s[..i].to_owned();
        }
    }
    s.to_owned()
}

/// LOCAL's `fmtSize`, with binary unit names (1 KiB = 1,024 bytes), as everywhere in the UI.
pub fn fmt_size(n: u64) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MiB", n as f64 / 1024.0 / 1024.0)
    } else if n >= 1024 {
        format!("{} KiB", (n as f64 / 1024.0).round() as u64)
    } else {
        format!("{n} B")
    }
}

/// Names sorted without case first (close to Node's `localeCompare`), then by case.
pub fn name_order(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

enum ToolError {
    Refused(String),
    NotFound,
    Other(String),
}

impl From<Refused> for ToolError {
    fn from(r: Refused) -> Self {
        Self::Refused(r.0)
    }
}

impl From<std::io::Error> for ToolError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::NotFound {
            Self::NotFound
        } else {
            Self::Other(e.to_string())
        }
    }
}

impl From<OpenFail> for ToolError {
    fn from(e: OpenFail) -> Self {
        match e {
            OpenFail::Refused(r) => r.into(),
            OpenFail::Io(e) => e.into(),
        }
    }
}

fn refused(message: impl Into<String>) -> ToolError {
    ToolError::Refused(message.into())
}

/// Reads at most `max` bytes from an open file; `None` when it holds more than that.
pub(crate) fn read_capped(
    opened: &mut win_fs::Opened,
    max: u64,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    (&mut opened.file).take(max + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= max).then_some(bytes))
}

type ToolResult = Result<(String, String, String), ToolError>; // path, summary, output

/// JavaScript's `String(value)` for a path or a search text. A list or an object is not text.
fn as_text(value: Option<&Value>) -> Result<String, ToolError> {
    match value {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(Value::Number(n)) => Ok(n.to_string()),
        Some(Value::Bool(b)) => Ok(b.to_string()),
        Some(_) => Err(refused("Give a path as text.")),
    }
}

/// One entry seen while walking or listing: what it is, without following links.
struct Entry {
    full: PathBuf,
    info: DirEntryInfo,
}

/// The entries of the folder `dir`, sorted by name, listed from the folder's own handle.
/// `dir` must open as exactly itself (no link on the way, see [`open_exact`]).
fn read_entries(dir: &Path) -> Result<Vec<Entry>, ToolError> {
    read_entries_up_to(dir, usize::MAX)
}

/// [`read_entries`], reading not much more than `most` of them.
fn read_entries_up_to(dir: &Path, most: usize) -> Result<Vec<Entry>, ToolError> {
    let opened = open_exact(dir)?;
    if !opened.dir {
        return Err(refused(format!(
            "{} is a file, not a folder.",
            dir.display()
        )));
    }
    let mut out: Vec<Entry> = win_fs::list_dir_up_to(&opened, most)?
        .into_iter()
        .map(|info| Entry {
            full: dir.join(&info.name),
            info,
        })
        .collect();
    out.sort_by(|a, b| name_order(&a.info.name, &b.info.name));
    Ok(out)
}

enum Walked {
    File { full: PathBuf, name: String },
    Stop,
}

/// LOCAL's `walk`: breadth-first, skipping links, secrets and noise folders, with a file and a
/// time limit (the time spent by the caller between files counts, as in LOCAL's generator).
struct Walk {
    queue: VecDeque<PathBuf>,
    pending: VecDeque<Entry>,
    began: Instant,
    /// Every entry seen, folders and skipped names included (security review 2026-12-09:
    /// a tree of folders alone used to be walked without any limit).
    seen: usize,
    done: bool,
    cancel: CancelToken,
    context: bool,
    max_entries: usize,
    max_time: Duration,
    /// S16: what was left out and why, when the caller shows it (a knowledge folder).
    skipped: Option<Vec<(PathBuf, &'static str)>>,
    /// S16: folders that could not be read, so nothing is known about what is in them.
    unreadable: Vec<PathBuf>,
}

impl Walk {
    fn new(start: PathBuf, cancel: &CancelToken) -> Self {
        Self {
            queue: VecDeque::from([start]),
            pending: VecDeque::new(),
            began: Instant::now(),
            seen: 0,
            done: false,
            cancel: cancel.clone(),
            context: false,
            max_entries: WALK_MAX_FILES,
            max_time: WALK_MAX_TIME,
            skipped: None,
            unreadable: Vec::new(),
        }
    }

    fn skip(&mut self, path: PathBuf, reason: &'static str) {
        if let Some(skipped) = &mut self.skipped {
            skipped.push((path, reason));
        }
    }
}

impl Iterator for Walk {
    type Item = Walked;

    fn next(&mut self) -> Option<Walked> {
        if self.done {
            return None;
        }
        loop {
            let Some(e) = self.pending.pop_front() else {
                let dir = self.queue.pop_front()?;
                // S16: one more than may still be looked at, so the walk stops at its limit
                // without reading a huge folder to its end first.
                let most = if self.skipped.is_some() {
                    (self.max_entries + 1).saturating_sub(self.seen)
                } else {
                    usize::MAX
                };
                match read_entries_up_to(&dir, most) {
                    Ok(entries) => self.pending.extend(entries),
                    Err(_) if self.skipped.is_some() => {
                        self.unreadable.push(dir.clone());
                        self.skip(dir, "The folder could not be read");
                    }
                    Err(_) => {}
                }
                continue;
            };
            // The limits apply to every entry; Stop also ends a search when cancelled.
            self.seen += 1;
            if self.seen > self.max_entries
                || self.began.elapsed() > self.max_time
                || self.cancel.is_cancelled()
            {
                self.done = true;
                return Some(Walked::Stop);
            }
            if e.info.is_private() || (self.context && super::policy::is_hidden_name(&e.info.name))
            {
                let why = if e.info.link {
                    "A link. Links are never followed"
                } else if e.info.offline {
                    "Stored online only (a cloud placeholder)"
                } else {
                    "A hidden or system item"
                };
                self.skip(e.full, why);
                continue;
            }
            if e.info.dir {
                let lower = e.info.name.to_lowercase();
                let generated = self.context && matches!(lower.as_str(), ".git" | "target");
                if is_secret_name(&e.info.name, true) {
                    self.skip(e.full, "A folder that may hold secrets");
                } else if generated || NOISE_DIRS.contains(&lower.as_str()) {
                    self.skip(e.full, "Generated or downloaded files");
                } else {
                    self.queue.push_back(e.full);
                }
            } else {
                if is_secret_name(&e.info.name, false) {
                    self.skip(e.full, "A file that may hold secrets");
                    continue;
                }
                return Some(Walked::File {
                    full: e.full,
                    name: e.info.name,
                });
            }
        }
    }
}

/// The context index uses the same bounded walk and checked file handles as text search.
/// Calls `visit` for each file and returns false when the walk stopped early (the entry or
/// time limit, or a cancel), so the caller knows it saw only part of the folder.
pub(super) fn context_files(
    root: &Path,
    cancel: &CancelToken,
    mut visit: impl FnMut(PathBuf),
) -> bool {
    let mut walk = Walk::new(root.to_path_buf(), cancel);
    walk.context = true;
    for entry in walk {
        match entry {
            Walked::File { full, .. } => visit(full),
            Walked::Stop => return false,
        }
    }
    true
}

/// S16: the files of a knowledge folder.
pub(crate) struct FolderFiles {
    pub files: Vec<PathBuf>,
    pub skipped: Vec<(PathBuf, &'static str)>,
    /// Folders that could not be read (also in `skipped`): what is in them is not known.
    pub unreadable: Vec<PathBuf>,
    /// The walk stopped at a limit (or was cancelled) before it saw everything.
    pub partial: bool,
}

/// S16: every file a knowledge folder may use, by the same walk and the same rules as the
/// workspace, with what was left out. It may look at more entries: it runs when asked, not
/// before every reply.
pub(crate) fn folder_files(
    root: &Path,
    max_entries: usize,
    max_time: Duration,
    cancel: &CancelToken,
) -> FolderFiles {
    let mut walk = Walk::new(root.to_path_buf(), cancel);
    walk.context = true;
    walk.max_entries = max_entries;
    walk.max_time = max_time;
    walk.skipped = Some(Vec::new());
    let mut files = Vec::new();
    let mut partial = false;
    for entry in walk.by_ref() {
        match entry {
            Walked::File { full, .. } => files.push(full),
            Walked::Stop => {
                partial = true;
                break;
            }
        }
    }
    FolderFiles {
        files,
        skipped: walk.skipped.unwrap_or_default(),
        unreadable: walk.unreadable,
        partial,
    }
}

/// The walk's entry limit, for tests of what a partial walk does.
#[cfg(test)]
pub(super) const CONTEXT_WALK_MAX_ENTRIES: usize = WALK_MAX_FILES;

pub(super) fn open_context_file(root: &Path, path: &Path) -> Option<win_fs::Opened> {
    let opened = open_exact(path).ok()?;
    super::policy::check_handle(&opened, path, root).ok()?;
    (!opened.dir && opened.size <= SEARCH_MAX_FILE_BYTES && opened.links == 1).then_some(opened)
}

pub(super) fn context_text(opened: &mut win_fs::Opened) -> Option<String> {
    let bytes = read_capped(opened, SEARCH_MAX_FILE_BYTES).ok()??;
    if looks_binary(&bytes) {
        return None;
    }
    decode_text(&bytes)
}

/// A picture, a PDF, or a zero byte in something that is not UTF-16 text.
pub(crate) fn looks_binary(bytes: &[u8]) -> bool {
    detect_format(bytes).is_some()
        || (bytes.contains(&0)
            && !bytes.starts_with(&[0xff, 0xfe])
            && !bytes.starts_with(&[0xfe, 0xff]))
}

/// LOCAL's `startFolders`: every allowed folder, the only one for `.`, or one folder inside.
fn start_folders(folders: &[String], p: Option<&Value>) -> Result<Vec<PathBuf>, ToolError> {
    let text = match p {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(v) => Some(as_text(Some(v))?),
    };
    let Some(text) = text.filter(|t| t != ".") else {
        if p.and_then(Value::as_str) == Some(".") && folders.len() == 1 {
            return Ok(vec![PathBuf::from(&folders[0])]);
        }
        return Ok(folders.iter().map(PathBuf::from).collect());
    };
    let place = resolve_allowed(folders, &text)?;
    if !open_allowed(&place)?.dir {
        return Err(refused(format!(
            "{} is a file, not a folder.",
            place.abs.display()
        )));
    }
    // Listed later through `read_entries`, which opens it again and checks it is still exactly
    // this folder.
    Ok(vec![place.abs])
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        one.to_owned()
    } else {
        many.to_owned()
    }
}

fn list_folder(folders: &[String], args: &serde_json::Map<String, Value>) -> ToolResult {
    let dot = Value::String(".".to_owned());
    let dir = start_folders(folders, Some(args.get("path").unwrap_or(&dot)))?
        .into_iter()
        .next()
        .ok_or_else(|| refused("No folders are allowed."))?;
    let mut entries = read_entries(&dir)?;
    entries.sort_by(|a, b| match (a.info.dir, b.info.dir) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => name_order(&a.info.name, &b.info.name),
    });
    let mut lines = Vec::new();
    let mut hidden = 0;
    for e in entries {
        let e = e.info;
        if e.is_private() {
            hidden += 1;
        } else if e.dir {
            if is_secret_name(&e.name, true) {
                hidden += 1;
            } else {
                lines.push(format!("{}/", e.name));
            }
        } else {
            if is_secret_name(&e.name, false) {
                hidden += 1;
                continue;
            }
            // The size from the folder listing: nothing is opened.
            lines.push(format!("{}  ({})", e.name, fmt_size(e.size)));
        }
    }
    let shown: Vec<&str> = lines.iter().take(LIST_MAX).map(String::as_str).collect();
    let body = if shown.is_empty() {
        "(empty)".to_owned()
    } else {
        shown.join("\n")
    };
    let mut out = format!("Folder {}\n{body}", dir.display());
    if lines.len() > LIST_MAX {
        out.push_str(&format!("\n... and {} more", lines.len() - LIST_MAX));
    }
    if hidden > 0 {
        out.push_str(&format!(
            "\n({hidden} link or private item{} not shown)",
            plural(hidden, "", "s")
        ));
    }
    let base = dir.file_name().map_or_else(
        || dir.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    Ok((
        dir.display().to_string(),
        format!("Listed {base} ({} items)", lines.len()),
        out,
    ))
}

/// `Number.isInteger(v) ? v : 1`.
fn start_line(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| {
                n.as_f64()
                    .filter(|f| f.is_finite() && f.fract() == 0.0)
                    .map(|f| f.clamp(i64::MIN as f64, i64::MAX as f64) as i64)
            })
            .unwrap_or(1),
        _ => 1,
    }
}

/// A plain file with one name only (a hard link could be the same file as one outside). The
/// count comes from the open handle.
fn check_single_link(opened: &win_fs::Opened, abs: &Path) -> Result<(), ToolError> {
    if opened.links == 1 {
        Ok(())
    } else {
        Err(refused(format!(
            "Refused: {} is a hard link (it may be a file outside the allowed folders), so it is never read.",
            abs.display()
        )))
    }
}

fn too_big_to_read(abs: &Path, size: u64) -> ToolError {
    refused(format!(
        "{} is too big to read ({}; the limit is 5 MiB).",
        abs.display(),
        fmt_size(size)
    ))
}

fn read_file(folders: &[String], args: &serde_json::Map<String, Value>) -> ToolResult {
    let requested = as_text(args.get("path"))?;
    let place = resolve_allowed(folders, &requested)?;
    let abs = place.abs.clone();
    let mut opened = open_allowed(&place)?;
    if opened.dir {
        return Err(refused(format!(
            "{} is a folder. Use list_folder.",
            abs.display()
        )));
    }
    if opened.size > READ_MAX_BYTES {
        return Err(too_big_to_read(&abs, opened.size));
    }
    check_single_link(&opened, &abs)?;
    let Some(bytes) = read_capped(&mut opened, READ_MAX_BYTES)? else {
        return Err(too_big_to_read(&abs, READ_MAX_BYTES + 1));
    };
    let text = match detect_format(&bytes) {
        Some(Format::Pdf) => {
            return Err(refused(format!(
                "{} is a PDF. Lookups here read text and code files only; the owner can attach the PDF instead.",
                abs.display()
            )));
        }
        Some(Format::Png | Format::Jpeg) => {
            return Err(refused(format!(
                "{} is an image. Lookups read text only; the owner can attach it instead.",
                abs.display()
            )));
        }
        _ => decode_text(&bytes),
    };
    let Some(text) = text else {
        return Err(refused(format!(
            "{} is not a text file, so it can't be read.",
            abs.display()
        )));
    };
    let lines: Vec<&str> = text.split('\n').collect();
    let total = lines.len() as i64;
    let start = start_line(args.get("start_line")).min(total).max(1);
    let mut out = String::new();
    let mut out_len = 0;
    let mut end = start - 1;
    for (i, line) in lines.iter().enumerate().skip((start - 1) as usize) {
        let line_len = js_len(line);
        if out_len + line_len + 1 > READ_MAX_CHARS && end >= start {
            break;
        }
        let piece = js_slice(line, READ_MAX_CHARS);
        out_len += js_len(&piece) + 1;
        out.push_str(&piece);
        out.push('\n');
        end = i as i64 + 1;
    }
    let more = end < total;
    let head = format!("File {} (lines {start}-{end} of {total})", abs.display());
    let tail = if more {
        format!(
            "\n[More below. Call read_file with start_line {} to continue.]",
            end + 1
        )
    } else {
        String::new()
    };
    Ok((
        abs.display().to_string(),
        format!("Read {} (lines {start}–{end} of {total})", file_name(&abs)),
        format!("{head}\n{out}{tail}"),
    ))
}

fn joined(starts: &[PathBuf]) -> String {
    starts
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn search_text(
    folders: &[String],
    args: &serde_json::Map<String, Value>,
    cancel: &CancelToken,
) -> ToolResult {
    let query = as_text(args.get("query"))?.trim().to_owned();
    if query.is_empty() {
        return Err(refused("Give some text to search for."));
    }
    if js_len(&query) > 200 {
        return Err(refused("Search text is too long (max 200 characters)."));
    }
    let needle = query.to_lowercase();
    let starts = start_folders(folders, args.get("path"))?;
    let mut hits = Vec::new();
    let mut scanned = 0;
    let mut stopped = false;
    'outer: for s in &starts {
        for f in Walk::new(s.clone(), cancel) {
            let Walked::File { full, .. } = f else {
                stopped = true;
                break 'outer;
            };
            // Opened once and checked to be exactly this file (no link swapped in on the way),
            // then read through the same handle.
            let Ok(mut opened) = open_exact(&full) else {
                continue;
            };
            if opened.dir
                || opened.hidden_or_system
                || opened.size > SEARCH_MAX_FILE_BYTES
                || check_single_link(&opened, &full).is_err()
            {
                continue;
            }
            let Ok(Some(bytes)) = read_capped(&mut opened, SEARCH_MAX_FILE_BYTES) else {
                continue;
            };
            if detect_format(&bytes).is_some() {
                continue;
            }
            let Some(text) = decode_text(&bytes) else {
                continue;
            };
            scanned += 1;
            for (i, line) in text.split('\n').enumerate() {
                if line.to_lowercase().contains(&needle) {
                    hits.push(format!(
                        "{}:{}: {}",
                        full.display(),
                        i + 1,
                        js_slice(line.trim(), 200)
                    ));
                    if hits.len() >= SEARCH_MAX_HITS {
                        break 'outer;
                    }
                }
            }
        }
    }
    let n = hits.len();
    let mut out = format!(
        "Search for \"{query}\" in {}: {n} match{} in {scanned} text files\n{}",
        joined(&starts),
        plural(n, "", "es"),
        hits.join("\n")
    );
    if n >= SEARCH_MAX_HITS {
        out.push_str(&format!("\n[Stopped at {SEARCH_MAX_HITS} matches.]"));
    }
    if stopped {
        out.push_str("\n[Stopped early: too many files. Search a smaller folder.]");
    }
    Ok((
        joined(&starts),
        format!("Searched for “{query}” ({n} match{})", plural(n, "", "es")),
        out,
    ))
}

/// `*` and `?` wildcards, whole name, without case (LOCAL's `patternToTest`).
fn wildcard_match(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            mark = n;
            p += 1;
        } else if let Some(s) = star {
            p = s + 1;
            mark += 1;
            n = mark;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// LOCAL's `patternToTest`: a wildcard pattern, or else a part of the name.
pub fn name_matches(pattern: &str, name: &str) -> bool {
    let p = pattern.to_lowercase();
    let n = name.to_lowercase();
    if p.contains(['*', '?']) {
        let pc: Vec<char> = p.chars().collect();
        let nc: Vec<char> = n.chars().collect();
        wildcard_match(&pc, &nc)
    } else {
        n.contains(&p)
    }
}

fn find_files(
    folders: &[String],
    args: &serde_json::Map<String, Value>,
    cancel: &CancelToken,
) -> ToolResult {
    let pattern = as_text(args.get("pattern"))?.trim().to_owned();
    if pattern.is_empty() {
        return Err(refused("Give part of a file name, or a pattern like *.md."));
    }
    if js_len(&pattern) > 200 {
        return Err(refused("Pattern is too long."));
    }
    let starts = start_folders(folders, args.get("path"))?;
    let mut hits = Vec::new();
    let mut stopped = false;
    'outer: for s in &starts {
        for f in Walk::new(s.clone(), cancel) {
            let Walked::File { full, name } = f else {
                stopped = true;
                break 'outer;
            };
            if name_matches(&pattern, &name) {
                hits.push(full.display().to_string());
                if hits.len() >= FIND_MAX_HITS {
                    break 'outer;
                }
            }
        }
    }
    let n = hits.len();
    let mut out = format!(
        "Files matching \"{pattern}\" in {}: {n}\n{}",
        joined(&starts),
        hits.join("\n")
    );
    if n >= FIND_MAX_HITS {
        out.push_str(&format!("\n[Stopped at {FIND_MAX_HITS} results.]"));
    }
    if stopped {
        out.push_str("\n[Stopped early: too many files. Search a smaller folder.]");
    }
    Ok((
        joined(&starts),
        format!("Found files “{pattern}” ({n})"),
        out,
    ))
}

/// Runs one tool call. Never fails: a refusal or error comes back as text for the model.
/// Returns LOCAL's `{tool, args, ok, path, summary, output}`.
#[cfg(test)]
pub fn run_tool(folders: &[String], name: &str, raw_args: &Value) -> JsonObject {
    run_tool_cancellable(folders, name, raw_args, &CancelToken::new())
}

/// [`run_tool`] that also stops a search early when `cancel` is set (the owner pressed Stop).
pub fn run_tool_cancellable(
    folders: &[String],
    name: &str,
    raw_args: &Value,
    cancel: &CancelToken,
) -> JsonObject {
    let empty = serde_json::Map::new();
    let args = raw_args.as_object().unwrap_or(&empty);
    let args_value = JsonValue::from(Value::Object(args.clone()));
    let mut out = JsonObject::new();
    if !TOOL_NAMES.contains(&name) {
        let short = js_slice(name, 40);
        out.insert("tool", name);
        out.insert("args", args_value);
        out.insert("ok", false);
        out.insert("path", JsonValue::Null);
        out.insert("summary", format!("Refused unknown tool {short}"));
        out.insert(
            "output",
            format!(
                "Refused: there is no tool called {short}. Available: {}.",
                TOOL_NAMES.join(", ")
            ),
        );
        return out;
    }
    let result = match name {
        "list_folder" => list_folder(folders, args),
        "read_file" => read_file(folders, args),
        "search_text" => search_text(folders, args, cancel),
        _ => find_files(folders, args, cancel),
    };
    out.insert("tool", name);
    out.insert("args", args_value);
    match result {
        Ok((path, summary, output)) => {
            out.insert("ok", true);
            out.insert("path", path);
            out.insert("summary", summary);
            out.insert("output", output);
        }
        Err(e) => {
            let msg = match e {
                ToolError::Refused(m) => m,
                ToolError::NotFound => format!(
                    "Not found: {}",
                    args.get("path").map_or_else(String::new, |p| match p {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                ),
                ToolError::Other(m) => format!("Could not do that: {m}"),
            };
            refusal_fields(&mut out, args, msg);
        }
    }
    out
}

/// `ok: false`, the path asked for, the first line as the summary and the whole message as the
/// output: how every refusal reads.
fn refusal_fields(out: &mut JsonObject, args: &serde_json::Map<String, Value>, msg: String) {
    let path = match args.get("path") {
        Some(Value::String(s)) => JsonValue::from(s.as_str()),
        _ => JsonValue::Null,
    };
    out.insert("ok", false);
    out.insert("path", path);
    out.insert(
        "summary",
        js_slice(msg.split('\n').next().unwrap_or_default(), 120),
    );
    out.insert("output", msg);
}

/// A call the permission engine refused (S2b), in exactly the shape [`run_tool_cancellable`]
/// gives a refusal, so the chip and the model see the same form. Nothing is opened.
pub fn refusal_result(name: &str, raw_args: &Value, msg: &str) -> JsonObject {
    let empty = serde_json::Map::new();
    let args = raw_args.as_object().unwrap_or(&empty);
    let mut out = JsonObject::new();
    out.insert("tool", name);
    out.insert("args", JsonValue::from(Value::Object(args.clone())));
    refusal_fields(&mut out, args, msg.to_owned());
    out
}
