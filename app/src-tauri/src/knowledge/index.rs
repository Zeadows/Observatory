//! Indexing: list the sources, read each file through a checked handle, cut it into passages,
//! embed them on this PC and save them. Rows are saved in small batches, so stopping part way
//! (a cancel, a crash) keeps what was finished and the collection stays usable.

use super::limits::Limits;
use super::passages::{Kind, Passage, cut};
use super::store::{
    Collection, FileRow, FileState, KnowledgeStore, LeftOut, SKIPPED_LISTED, Skipped, Source,
    SourceKind,
};
use crate::dev::policy::{
    OpenFail, check_file_to_read, check_folder_to_allow, check_handle, check_path_text, is_within,
    key, norm, open_exact,
};
use crate::dev::tools::{fmt_size, folder_files, looks_binary, read_capped};
use crate::game_mode::GameMode;
use crate::retrieval::{
    Unusable, check_setting, document_input, hash, model_identity, pick_model, wanted_model,
};
use crate::uploads::service::PdfText;
use crate::win_fs::Opened;
use observatory_chats::{Format, decode_text, detect_format, new_chat_id, new_message_id, now_iso};
use observatory_ollama::{CancelToken, OllamaClient};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How much of a folder is looked at: it runs when asked, so it may take longer than the
/// workspace walk before a reply.
const WALK_ENTRIES: usize = 60_000;
const WALK_TIME: Duration = Duration::from_secs(60);
/// The first bytes, which show whether a file is a picture or another binary.
const HEAD_BYTES: u64 = 8 * 1024;
/// Passages embedded in one request.
const BATCH: usize = 16;
const EMBED_TIMEOUT: Duration = Duration::from_secs(120);
/// Files that are never documents by their name's ending, so a folder of photos is not opened
/// file by file. Anything else is judged by its first bytes.
const NOT_DOCUMENTS: &[(&str, &[&str])] = &[
    (
        "A picture",
        &[
            "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "tif", "tiff", "heic", "heif",
            "avif", "psd",
        ],
    ),
    (
        "A sound or video file",
        &[
            "mp3", "wav", "flac", "ogg", "opus", "m4a", "aac", "wma", "mp4", "m4v", "mkv", "mov",
            "avi", "webm", "wmv",
        ],
    ),
    (
        "An archive or disk image",
        &[
            "zip", "7z", "rar", "gz", "tgz", "bz2", "xz", "zst", "tar", "cab", "iso",
        ],
    ),
    ("A program", &["exe", "dll", "msi"]),
];
/// Said when a folder inside a source could not be opened.
const UNREADABLE: &str =
    "Some folders in it could not be read. What was indexed from them before is still used.";
/// Rows waiting to be saved together, at most this many or this long.
const SAVE_ROWS: usize = 25;
const SAVE_AFTER: Duration = Duration::from_secs(2);
/// How long the page has to read one PDF (its reader gives up after two minutes).
const PDF_WAIT: Duration = Duration::from_secs(150);

pub const NO_TEXT_PDF: &str =
    "No text found. It is probably scanned pages (pictures of text), which can’t be searched.";
const NO_TEXT: &str = "No text found.";

/// Receives the job's progress events.
pub type Sink<'a> = dyn FnMut(Value) + Send + 'a;

/// Which files a job reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// New files, files that changed, and files that failed or lack vectors.
    Changed,
    /// Every file again.
    All,
}

/// What a finished (or stopped) job did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub indexed: usize,
    pub unchanged: usize,
    pub no_text: usize,
    pub failed: usize,
    pub removed: usize,
    pub skipped: usize,
    pub cancelled: bool,
    /// Why vectors were not made for every file, if so.
    pub note: Option<String>,
}

// ---- the embedding model -----------------------------------------------------------------

/// Whether embedding search can be used now, for the page and for a job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Embedding {
    Ready {
        name: String,
        identity: String,
    },
    /// Turned off in the settings.
    Off,
    /// The setting names a cloud model, which is never used.
    Cloud(String),
    Missing(String),
    /// Ollama did not answer.
    Unreachable,
}

impl Embedding {
    pub fn find(client: &OllamaClient, setting: &str) -> Self {
        match check_setting(setting) {
            Err(Unusable::Off) => return Self::Off,
            Err(Unusable::Cloud) => return Self::Cloud(setting.trim().to_owned()),
            Ok(()) => {}
        }
        let Ok(models) = client
            .clone()
            .with_timeout(Duration::from_secs(5))
            .list_models()
        else {
            return Self::Unreachable;
        };
        match pick_model(models, setting) {
            Some(m) => Self::Ready {
                identity: model_identity(&m).unwrap_or_else(|| m.name.clone()),
                name: m.name,
            },
            None => Self::Missing(wanted_model(setting).to_owned()),
        }
    }

    /// Why only keywords are used, if so.
    pub fn problem(&self) -> Option<String> {
        match self {
            Self::Ready { .. } => None,
            Self::Off => Some(
                "Embedding search is turned off in Settings, so passages are found by keywords only."
                    .to_owned(),
            ),
            Self::Cloud(name) => Some(format!(
                "{name} is a cloud model, and those are never used for this. Passages are found by keywords only."
            )),
            Self::Missing(name) => Some(format!(
                "{name} is not installed, so passages are found by keywords only."
            )),
            Self::Unreachable => {
                Some("Ollama is not answering, so passages are found by keywords only.".to_owned())
            }
        }
    }

    pub fn to_json(&self) -> Value {
        let (state, model) = match self {
            Self::Ready { name, .. } => ("ready", Some(name)),
            Self::Off => ("off", None),
            Self::Cloud(name) => ("cloud", Some(name)),
            Self::Missing(name) => ("missing", Some(name)),
            Self::Unreachable => ("unreachable", None),
        };
        json!({ "state": state, "model": model, "note": self.problem() })
    }
}

// ---- PDFs, read by the page ----------------------------------------------------------------

type PdfAnswer = Result<PdfText, String>;

struct WaitingPdf {
    bytes: Vec<u8>,
    answer: Sender<PdfAnswer>,
}

/// PDFs waiting for the page's reader (pdf.js in its own worker is the app's only one). Rust
/// has already opened and checked the file; the page gets its bytes by a one-time id and sends
/// the text back.
pub struct PdfDesk {
    waiting: Mutex<HashMap<String, WaitingPdf>>,
    pub wait: Duration,
}

impl Default for PdfDesk {
    fn default() -> Self {
        Self {
            waiting: Mutex::default(),
            wait: PDF_WAIT,
        }
    }
}

impl PdfDesk {
    fn waiting(&self) -> std::sync::MutexGuard<'_, HashMap<String, WaitingPdf>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn put(&self, bytes: Vec<u8>) -> (String, Receiver<PdfAnswer>) {
        let (answer, got) = channel();
        let id = new_message_id();
        self.waiting()
            .insert(id.clone(), WaitingPdf { bytes, answer });
        (id, got)
    }

    /// The bytes of a waiting PDF.
    pub fn bytes(&self, id: &str) -> Result<Vec<u8>, String> {
        self.waiting()
            .get(id)
            .map(|w| w.bytes.clone())
            .ok_or_else(|| "That PDF is not waiting to be read.".to_owned())
    }

    /// The page's answer. `false` when nothing waits for it any more.
    pub fn answer(&self, id: &str, answer: PdfAnswer) -> bool {
        self.waiting()
            .remove(id)
            .is_some_and(|w| w.answer.send(answer).is_ok())
    }

    fn read(
        &self,
        bytes: Vec<u8>,
        label: &str,
        cancel: &CancelToken,
        sink: &mut Sink,
    ) -> Option<PdfAnswer> {
        let (id, got) = self.put(bytes);
        sink(json!({ "type": "pdf", "id": id, "label": label }));
        let until = Instant::now() + self.wait;
        let answer = loop {
            match got.recv_timeout(Duration::from_millis(100)) {
                Ok(answer) => break Some(answer),
                Err(_) if cancel.is_cancelled() => break None,
                Err(RecvTimeoutError::Timeout) if Instant::now() < until => {}
                Err(_) => {
                    break Some(Err(
                        "This PDF took too long to read. Index it again.".to_owned()
                    ));
                }
            }
        };
        self.waiting().remove(&id);
        answer
    }
}

// ---- listing the sources -------------------------------------------------------------------

/// One file to read: where it is, the root its handle is checked against, and its label.
struct Found {
    path: PathBuf,
    root: PathBuf,
    label: String,
}

/// What a source holds on disk now.
#[derive(Default)]
struct Listed {
    files: Vec<Found>,
    skipped: Vec<Skipped>,
    /// Folders in it (as labels; empty: the source itself) that could not be read.
    unreadable: Vec<String>,
    /// The walk ended early, so a file that is not in `files` may still be there.
    stopped: bool,
    /// The source itself can't be used.
    problem: Option<String>,
}

impl Listed {
    /// Whether nothing is known about the file `label`: it was not seen, but it was not looked
    /// for either.
    fn unknown(&self, label: &str) -> bool {
        self.stopped
            || self.unreadable.iter().any(|dir| {
                dir.is_empty()
                    || label
                        .strip_prefix(dir.as_str())
                        .is_some_and(|rest| rest.starts_with('/'))
            })
    }

    /// Why only part of the source was looked at.
    fn partial(&self) -> Option<String> {
        if self.stopped {
            Some("The folder is too big to look through completely, so only part of it is used. Add its subfolders separately.".to_owned())
        } else {
            (!self.unreadable.is_empty()).then(|| UNREADABLE.to_owned())
        }
    }
}

/// Why a file is left out by its name alone.
fn not_a_document(path: &Path) -> Option<&'static str> {
    let ending = path.extension()?.to_string_lossy().to_lowercase();
    NOT_DOCUMENTS
        .iter()
        .find(|(_, endings)| endings.contains(&ending.as_str()))
        .map(|(reason, _)| *reason)
}

fn label_of(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Lists a source again by the rules it was added by.
fn list_source(source: &Source, cancel: &CancelToken) -> Listed {
    let mut out = Listed::default();
    match source.kind {
        SourceKind::File => match check_file_to_read(Path::new(&source.path)) {
            Ok((path, root)) => {
                let label = path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                out.files.push(Found { path, root, label });
            }
            Err(e) => out.problem = Some(e),
        },
        SourceKind::Folder => match check_path_text(Path::new(&source.path))
            .and_then(|_| check_folder_to_allow(&source.path))
        {
            Ok(real) => {
                let root = PathBuf::from(real);
                let walked = folder_files(&root, WALK_ENTRIES, WALK_TIME, cancel);
                out.stopped = walked.partial;
                out.unreadable = walked
                    .unreadable
                    .iter()
                    .map(|dir| label_of(&root, dir))
                    .collect();
                out.skipped = walked
                    .skipped
                    .into_iter()
                    .map(|(path, reason)| Skipped {
                        path: label_of(&root, &path),
                        reason: reason.to_owned(),
                    })
                    .collect();
                for path in walked.files {
                    let label = label_of(&root, &path);
                    if let Some(reason) = not_a_document(&path) {
                        out.skipped.push(Skipped {
                            path: label,
                            reason: reason.to_owned(),
                        });
                    } else {
                        out.files.push(Found {
                            label,
                            root: root.clone(),
                            path,
                        });
                    }
                }
            }
            Err(e) => out.problem = Some(e),
        },
    }
    out
}

fn files_full(limit: usize) -> String {
    format!(
        "A collection holds at most {limit} files, so the rest were left out. The limit is under Limits on this page."
    )
}

/// What changed on disk since a source was indexed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Changes {
    pub new: usize,
    pub changed: usize,
    pub missing: usize,
    pub problem: Option<String>,
}

pub fn modified_of(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| u64::try_from(d.as_nanos()).ok())
        .unwrap_or(0)
}

/// How an indexed file compares with the disk now. Only its size and time are looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OnDisk {
    Same,
    Changed,
    Missing,
    /// Its stored path is not one that may be looked at (it leads to the network, say).
    Unchecked,
}

/// How a row's file compares with the disk. `root` is its source's path when that passed
/// [`check_path_text`]; without it, or for a name that leads out of it, nothing is touched.
pub fn stored_on_disk(c: &Collection, row: &FileRow, root: Option<&Path>) -> OnDisk {
    match root.zip(c.path_of(row)) {
        Some((root, path)) if is_within(&norm(&path), root) => {
            on_disk(&path, row.bytes, row.modified)
        }
        _ => OnDisk::Unchecked,
    }
}

fn on_disk(path: &Path, bytes: u64, modified: u64) -> OnDisk {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && !crate::win_fs::is_link(&m) => {
            if m.len() == bytes && modified_of(&m) == modified {
                OnDisk::Same
            } else {
                OnDisk::Changed
            }
        }
        _ => OnDisk::Missing,
    }
}

/// Looks through a source without reading any file.
pub fn check_source(
    c: &Collection,
    source: &Source,
    limits: Limits,
    cancel: &CancelToken,
) -> Changes {
    let rows: HashMap<&str, &FileRow> = c
        .files
        .iter()
        .filter(|f| f.source == source.id)
        .map(|f| (f.label.as_str(), f))
        .collect();
    let listed = list_source(source, cancel);
    // A file that was left out has no row; it is not new each time.
    let left_out: HashMap<&str, &LeftOut> = source
        .left_out
        .iter()
        .map(|f| (f.path.as_str(), f))
        .collect();
    let mut changes = Changes {
        problem: listed.problem.clone(),
        ..Changes::default()
    };
    let mut seen = HashSet::new();
    for file in &listed.files {
        seen.insert(file.label.as_str());
        let label = file.label.as_str();
        let disk = match (rows.get(label), left_out.get(label)) {
            (Some(row), _) => on_disk(&file.path, row.bytes, row.modified),
            // It may be a document now: worth reading again, and nothing is lost if it is gone.
            (None, Some(f)) => match on_disk(&file.path, f.bytes, f.modified) {
                OnDisk::Changed => OnDisk::Changed,
                _ => OnDisk::Same,
            },
            (None, None) => {
                changes.new += 1;
                continue;
            }
        };
        match disk {
            OnDisk::Changed => changes.changed += 1,
            OnDisk::Missing => changes.missing += 1,
            OnDisk::Same | OnDisk::Unchecked => {}
        }
    }
    // Files over the limit stay out, which the collection says; they are not news each time.
    changes.new = changes.new.min(limits.files.saturating_sub(c.files.len()));
    if listed.problem.is_none() {
        changes.missing += rows
            .keys()
            .filter(|l| !seen.contains(*l) && !listed.unknown(l))
            .count();
    }
    changes
}

// ---- reading one file ----------------------------------------------------------------------

enum Content {
    Text(String),
    Pdf(Vec<u8>),
    /// Not a document (a picture, a program): left out with its reason.
    NotText(&'static str),
}

/// Why a file has no passages from this run. `keep`: what was indexed before stays (the file
/// could not be read just now, which says nothing about its text).
struct Failed {
    reason: String,
    keep: bool,
}

fn failed(reason: impl Into<String>, keep: bool) -> Failed {
    Failed {
        reason: reason.into(),
        keep,
    }
}

fn open(found: &Found) -> Result<Opened, Failed> {
    let opened = open_exact(&found.path).map_err(|e| match e {
        OpenFail::Refused(r) => failed(r.0, false),
        OpenFail::Io(e) => failed(format!("It could not be opened ({e})."), true),
    })?;
    check_handle(&opened, &found.path, &found.root).map_err(|r| failed(r.0, false))?;
    if opened.dir {
        return Err(failed("It is a folder now.", false));
    }
    if opened.links != 1 {
        return Err(failed(
            "It has a second name elsewhere (a hard link), so it is not read.",
            false,
        ));
    }
    Ok(opened)
}

fn read(opened: &mut Opened, limits: Limits) -> Result<(Content, String), Failed> {
    let io = |e: std::io::Error| failed(format!("It could not be read ({e})."), true);
    let mut head = Vec::new();
    (&mut opened.file)
        .take(HEAD_BYTES)
        .read_to_end(&mut head)
        .map_err(io)?;
    let pdf = detect_format(&head) == Some(Format::Pdf);
    if !pdf && looks_binary(&head) {
        let why = if detect_format(&head).is_some() {
            "A picture"
        } else {
            "Not a text or PDF file"
        };
        return Ok((Content::NotText(why), String::new()));
    }
    let size = opened.size;
    let too_big = || {
        failed(
            format!(
                "It is bigger than the {} MiB limit ({}). The limit is under Limits on this page.",
                limits.file_mib,
                fmt_size(size)
            ),
            false,
        )
    };
    let max = limits.file_mib * 1024 * 1024;
    if size > max {
        return Err(too_big());
    }
    opened.file.seek(SeekFrom::Start(0)).map_err(io)?;
    let Some(bytes) = read_capped(opened, max).map_err(io)? else {
        return Err(too_big());
    };
    let digest = hash(&bytes);
    if pdf {
        return Ok((Content::Pdf(bytes), digest));
    }
    if looks_binary(&bytes) {
        return Ok((Content::NotText("Not a text or PDF file"), digest));
    }
    Ok(match decode_text(&bytes) {
        Some(text) => (Content::Text(text), digest),
        None => (
            Content::NotText("Its text is in an old encoding. Save it as UTF-8"),
            digest,
        ),
    })
}

// ---- the job -------------------------------------------------------------------------------

pub struct Job<'a> {
    pub store: &'a KnowledgeStore,
    pub client: &'a OllamaClient,
    pub game: &'a GameMode,
    pub pdfs: &'a PdfDesk,
    pub limits: Limits,
    pub embedding: Embedding,
    pub cpu_only: bool,
    pub cancel: &'a CancelToken,
    pub sink: &'a mut Sink<'a>,
}

/// What became of one file.
enum Outcome {
    Row(Box<FileRow>),
    /// Left out of the collection, with the reason and the file's size and time.
    LeftOut(&'static str, u64, u64),
}

impl Job<'_> {
    /// Indexes `only` (or every source) of a collection.
    pub fn run(mut self, id: &str, only: Option<&[String]>, mode: Mode) -> Result<Summary, String> {
        let result = self.run_all(id, only, mode);
        self.store.forget_pending();
        result
    }

    fn run_all(
        &mut self,
        id: &str,
        only: Option<&[String]>,
        mode: Mode,
    ) -> Result<Summary, String> {
        let c = self.store.get(id)?;
        let sources: Vec<Source> = c
            .sources
            .iter()
            .filter(|s| only.is_none_or(|o| o.contains(&s.id)))
            .cloned()
            .collect();
        let mut summary = Summary {
            note: self.embedding.problem(),
            ..Summary::default()
        };
        (self.sink)(json!({ "type": "scanning" }));
        let mut work = Vec::new();
        for source in &sources {
            let listed = list_source(source, self.cancel);
            if self.cancel.is_cancelled() {
                summary.cancelled = true;
                return Ok(summary);
            }
            summary.skipped += listed.skipped.len();
            summary.removed += self.save_listing(id, source, &listed)?;
            work.extend(
                listed
                    .files
                    .into_iter()
                    .map(|f| (source.id.clone(), source.kind, f)),
            );
        }
        let before: HashMap<(String, String), FileRow> = c
            .files
            .iter()
            .map(|f| ((f.source.clone(), f.label.clone()), f.clone()))
            .collect();
        let known: HashMap<(String, String), LeftOut> = c
            .sources
            .iter()
            .flat_map(|s| {
                s.left_out
                    .iter()
                    .map(|f| ((s.id.clone(), f.path.clone()), f.clone()))
            })
            .collect();
        let now = self.store.get(id)?;
        let mut passages: usize = now.passages();
        let mut held = now.files.len();
        drop(now);
        let mut full: HashSet<String> = HashSet::new();
        let total = work.len();
        let mut done: Vec<FileRow> = Vec::new();
        let mut left_out: Vec<(String, LeftOut)> = Vec::new();
        let mut saved_at = Instant::now();
        for (n, (source, kind, file)) in work.into_iter().enumerate() {
            if !self.wait() {
                summary.cancelled = true;
                break;
            }
            let at = (source.clone(), file.label.clone());
            let old = before.get(&at);
            if mode == Mode::Changed
                && old.is_none()
                && known
                    .get(&at)
                    .is_some_and(|f| on_disk(&file.path, f.bytes, f.modified) == OnDisk::Same)
            {
                summary.skipped += 1;
                continue;
            }
            // Only documents count, so this is known one file at a time. The files already in
            // the collection are still kept up to date.
            if old.is_none() && held >= self.limits.files {
                full.insert(source);
                continue;
            }
            (self.sink)(json!({
                "type": "file", "done": n, "total": total, "label": file.label,
            }));
            if mode == Mode::Changed && old.is_some_and(|o| self.unchanged(&file, o)) {
                summary.unchanged += 1;
                continue;
            }
            // A question may have found the old ones lost meanwhile, so they may be gone already.
            let others = passages.saturating_sub(old.map_or(0, |o| o.passages));
            let Some(outcome) = self.file(id, &source, &file, old, others) else {
                summary.cancelled = true;
                break;
            };
            passages = others;
            match outcome {
                Outcome::Row(row) => {
                    passages += row.passages;
                    held += usize::from(old.is_none());
                    match row.state {
                        FileState::Indexed => summary.indexed += 1,
                        FileState::NoText => summary.no_text += 1,
                        FileState::Failed => summary.failed += 1,
                    }
                    done.push(*row);
                }
                Outcome::LeftOut(reason, ..) if kind == SourceKind::File => {
                    summary.failed += 1;
                    held += usize::from(old.is_none());
                    done.push(blank_row(
                        &source,
                        &file,
                        old,
                        FileState::Failed,
                        Some(reason.into()),
                    ));
                }
                Outcome::LeftOut(reason, bytes, modified) => {
                    summary.skipped += 1;
                    held = held.saturating_sub(usize::from(old.is_some()));
                    left_out.push((
                        source,
                        LeftOut {
                            path: file.label,
                            reason: reason.to_owned(),
                            bytes,
                            modified,
                        },
                    ));
                }
            }
            if done.len() >= SAVE_ROWS || saved_at.elapsed() >= SAVE_AFTER {
                self.save_rows(id, &mut done, &mut left_out)?;
                saved_at = Instant::now();
            }
        }
        self.save_rows(id, &mut done, &mut left_out)?;
        self.say_full(id, &full)?;
        if summary.note.is_none() {
            summary.note = self.embedding.problem();
        }
        Ok(summary)
    }

    /// Waits while a game runs. False when the job was cancelled.
    fn wait(&mut self) -> bool {
        let sink = &mut self.sink;
        self.game.wait(self.cancel, |paused| {
            sink(json!({ "type": "paused", "paused": paused }));
        })
    }

    fn unchanged(&self, file: &Found, old: &FileRow) -> bool {
        let vectors = match &self.embedding {
            Embedding::Ready { identity, .. } => {
                old.state == FileState::NoText || old.model.as_ref() == Some(identity)
            }
            _ => true,
        };
        vectors
            && old.state != FileState::Failed
            && old.modified != 0
            && on_disk(&file.path, old.bytes, old.modified) == OnDisk::Same
    }

    /// Says on each source in `full` that some of its files did not fit in the collection.
    fn say_full(&self, id: &str, full: &HashSet<String>) -> Result<(), String> {
        if full.is_empty() {
            return Ok(());
        }
        let text = files_full(self.limits.files);
        self.store.update(id, |c| {
            for s in c.sources.iter_mut().filter(|s| full.contains(&s.id)) {
                match s.kind {
                    SourceKind::File => s.problem = Some(text.clone()),
                    SourceKind::Folder => {
                        s.partial = Some(match s.partial.take() {
                            Some(other) => format!("{text} {other}"),
                            None => text.clone(),
                        });
                    }
                }
            }
            Ok(())
        })?;
        Ok(())
    }

    /// Records what a source holds now, and drops the rows of files that are gone. Returns how
    /// many went. A source that can't be used keeps its rows: they still work. So does a file
    /// in a folder that could not be read just now.
    fn save_listing(&self, id: &str, source: &Source, listed: &Listed) -> Result<usize, String> {
        let present: HashSet<&str> = listed.files.iter().map(|f| f.label.as_str()).collect();
        let mut removed = 0;
        self.store.update(id, |c| {
            let Some(s) = c.sources.iter_mut().find(|s| s.id == source.id) else {
                return Ok(());
            };
            s.problem.clone_from(&listed.problem);
            if listed.problem.is_some() {
                return Ok(());
            }
            s.partial = listed.partial();
            s.skipped_total = listed.skipped.len();
            s.skipped = listed
                .skipped
                .iter()
                .take(SKIPPED_LISTED)
                .cloned()
                .collect();
            let keep = |label: &str| present.contains(label) || listed.unknown(label);
            s.left_out.retain(|f| keep(&f.path));
            let before = c.files.len();
            c.files.retain(|f| f.source != source.id || keep(&f.label));
            removed = before - c.files.len();
            Ok(())
        })?;
        Ok(removed)
    }

    fn save_rows(
        &self,
        id: &str,
        done: &mut Vec<FileRow>,
        left_out: &mut Vec<(String, LeftOut)>,
    ) -> Result<(), String> {
        if done.is_empty() && left_out.is_empty() {
            return Ok(());
        }
        self.store.update(id, |c| {
            for row in done.drain(..) {
                let Some(s) = c.sources.iter_mut().find(|s| s.id == row.source) else {
                    continue;
                };
                s.left_out.retain(|f| f.path != row.label);
                match c
                    .files
                    .iter_mut()
                    .find(|f| f.source == row.source && f.label == row.label)
                {
                    Some(old) => *old = row,
                    None => c.files.push(row),
                }
            }
            for (source, item) in left_out.drain(..) {
                c.files
                    .retain(|f| f.source != source || f.label != item.path);
                if let Some(s) = c.sources.iter_mut().find(|s| s.id == source) {
                    match s.left_out.iter_mut().find(|f| f.path == item.path) {
                        Some(old) => *old = item,
                        None => s.left_out.push(item),
                    }
                }
            }
            c.files
                .sort_by_cached_key(|f| (f.source.clone(), f.label.to_lowercase()));
            Ok(())
        })?;
        Ok(())
    }

    /// Reads, cuts, embeds and stores one file. `None`: cancelled, and nothing changed.
    fn file(
        &mut self,
        id: &str,
        source: &str,
        file: &Found,
        old: Option<&FileRow>,
        others: usize,
    ) -> Option<Outcome> {
        let mut row = blank_row(source, file, old, FileState::Indexed, None);
        let fail = |f: Failed| {
            Some(Outcome::Row(Box::new(match old {
                // Its earlier passages are still the best there is.
                Some(o) if f.keep && o.data.is_some() => FileRow {
                    state: FileState::Failed,
                    reason: Some(format!(
                        "{} What was indexed before is still used.",
                        f.reason
                    )),
                    ..o.clone()
                },
                _ => blank_row(source, file, old, FileState::Failed, Some(f.reason)),
            })))
        };
        let mut opened = match open(file) {
            Ok(o) => o,
            Err(f) => return fail(f),
        };
        row.bytes = opened.size;
        row.modified = opened.file.metadata().map_or(0, |m| modified_of(&m));
        let (content, digest) = match read(&mut opened, self.limits) {
            Ok(c) => c,
            Err(f) => return fail(f),
        };
        drop(opened);
        row.hash = digest;
        let (text, kind) = match content {
            Content::NotText(why) => {
                return Some(Outcome::LeftOut(why, row.bytes, row.modified));
            }
            Content::Text(text) => (text, Kind::of_name(&file.label)),
            Content::Pdf(bytes) => {
                match self.pdfs.read(bytes, &file.label, self.cancel, self.sink)? {
                    Ok(pdf) => {
                        row.pages = u32::try_from(pdf.pages).ok();
                        row.truncated = pdf.truncated;
                        (pdf.text, Kind::Pdf)
                    }
                    Err(e) => return fail(failed(e, true)),
                }
            }
        };
        let room = self.limits.passages.saturating_sub(others);
        let passages = cut(&text, kind, room + 1);
        if passages.is_empty() {
            row.state = FileState::NoText;
            row.reason = Some(
                if kind == Kind::Pdf {
                    NO_TEXT_PDF
                } else {
                    NO_TEXT
                }
                .to_owned(),
            );
            return Some(Outcome::Row(Box::new(row)));
        }
        if passages.len() > room {
            return fail(failed(
                format!(
                    "The collection is full: it holds at most {} passages, and this file needs more than the {room} left. The limit is under Limits on this page.",
                    self.limits.passages
                ),
                false,
            ));
        }
        let vectors = self.embed(&file.label, &passages)?;
        let model = match &self.embedding {
            Embedding::Ready { identity, .. } => Some(identity.clone()),
            _ => None,
        };
        let vectors = model.as_deref().zip(vectors.as_deref());
        // The same text without a working model: what is there finds it by meaning too.
        if vectors.is_none()
            && let Some(o) = old
            && o.model.is_some()
            && o.hash == row.hash
            && o.data
                .as_deref()
                .is_some_and(|data| self.store.document(id, data).is_ok())
        {
            return Some(Outcome::Row(Box::new(FileRow {
                bytes: row.bytes,
                modified: row.modified,
                state: FileState::Indexed,
                reason: None,
                ..o.clone()
            })));
        }
        match self.store.write_passages(id, &passages, vectors) {
            Ok(data) => {
                row.model = vectors.map(|(model, _)| model.to_owned());
                row.passages = passages.len();
                row.data = Some(data);
                Some(Outcome::Row(Box::new(row)))
            }
            Err(e) => fail(failed(e, true)),
        }
    }

    /// One vector for each passage. `Some(None)` when there is no model to use: a failure turns
    /// embedding off for the rest of the job. `None`: cancelled.
    #[allow(clippy::option_option)]
    fn embed(&mut self, label: &str, passages: &[Passage]) -> Option<Option<Vec<Vec<f32>>>> {
        let Embedding::Ready { name, .. } = &self.embedding else {
            return Some(None);
        };
        let name = name.clone();
        let mut out: Vec<Vec<f32>> = Vec::with_capacity(passages.len());
        for batch in passages.chunks(BATCH) {
            if !self.wait() {
                return None;
            }
            let inputs: Vec<String> = batch
                .iter()
                .map(|p| {
                    let from = match &p.heading {
                        Some(h) => format!("{label} › {h}"),
                        None => label.to_owned(),
                    };
                    document_input(&name, &from, &p.text)
                })
                .collect();
            let got = {
                let _inference = self.game.inference();
                self.client
                    .clone()
                    .with_timeout(EMBED_TIMEOUT)
                    .embed_keeping(&name, &inputs, self.cpu_only, 30, self.cancel)
            };
            match got {
                Ok(vectors)
                    if out
                        .first()
                        .is_none_or(|first| vectors.iter().all(|v| v.len() == first.len())) =>
                {
                    out.extend(vectors);
                }
                _ if self.cancel.is_cancelled() => return None,
                _ => {
                    self.embedding = Embedding::Unreachable;
                    return Some(None);
                }
            }
            if passages.len() > BATCH {
                (self.sink)(json!({
                    "type": "embedding", "done": out.len(), "total": passages.len(),
                }));
            }
        }
        Some(Some(out))
    }
}

/// A row with no passages yet, keeping the file's id when it had one.
fn blank_row(
    source: &str,
    file: &Found,
    old: Option<&FileRow>,
    state: FileState,
    reason: Option<String>,
) -> FileRow {
    let meta = std::fs::symlink_metadata(&file.path).ok();
    FileRow {
        id: old.map_or_else(new_chat_id, |o| o.id.clone()),
        source: source.to_owned(),
        label: file.label.clone(),
        state,
        reason,
        bytes: meta.as_ref().map_or(0, std::fs::Metadata::len),
        modified: meta.as_ref().map_or(0, modified_of),
        hash: String::new(),
        passages: 0,
        pages: None,
        truncated: false,
        model: None,
        indexed_at: now_iso(),
        data: None,
    }
}

// ---- adding --------------------------------------------------------------------------------

/// Checks a picked file or folder and makes it a source. `Err` says why not.
pub fn new_source(c: &Collection, path: &Path, kind: SourceKind) -> Result<Source, String> {
    let path = match kind {
        SourceKind::File => check_file_to_read(path)?.0,
        SourceKind::Folder => PathBuf::from(
            check_folder_to_allow(&path.to_string_lossy())
                .map_err(|e| e.replace("can’t be allowed", "can’t be added"))?,
        ),
    };
    for s in &c.sources {
        let there = Path::new(&s.path);
        if key(there) == key(&path) {
            return Err("It is already in this collection.".to_owned());
        }
        // A file the folder left out (a generated folder, say) can still be added by itself.
        let covered = kind == SourceKind::Folder
            || c.files
                .iter()
                .filter(|f| f.source == s.id)
                .any(|f| c.path_of(f).is_some_and(|p| key(&p) == key(&path)));
        if s.kind == SourceKind::Folder && covered && crate::dev::policy::is_within(&path, there) {
            return Err(format!(
                "It is inside {}, which is already in this collection.",
                s.path
            ));
        }
        if kind == SourceKind::Folder && crate::dev::policy::is_within(there, &path) {
            return Err(format!(
                "It contains {}, which is already in this collection. Remove that first.",
                s.path
            ));
        }
    }
    Ok(Source {
        id: new_message_id(),
        kind,
        path: path.to_string_lossy().into_owned(),
        added_at: now_iso(),
        skipped: Vec::new(),
        skipped_total: 0,
        left_out: Vec::new(),
        partial: None,
        problem: None,
    })
}
