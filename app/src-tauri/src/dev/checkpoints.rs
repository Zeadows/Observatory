//! H2: checkpoints, Observatory's own record of every change the model made, so each one can be
//! undone without git.
//!
//! Before a file is changed or deleted its whole content is copied here, and every step
//! (a change, a new file or folder, a move, a deletion) is written down with the SHA-256 of
//! what it left behind, **before** the change is made. Undo (`dev/edits.rs`) compares that hash
//! with the file as it is now and refuses when they differ, so work done after the model's
//! change is never overwritten.
//!
//! Layout, under the app's data folder (`<data>/checkpoints`, never inside a project):
//!
//! ```text
//! checkpoints/<task>/task.json     the task: chat, reply, when, and its steps
//! checkpoints/<task>/<n>.before    the content before step n (changes and deletions only)
//! checkpoints/<task>/<n>.after     the intended content, while a write is in progress
//! ```
//!
//! A task is one reply (its id is the reply's message id). The store is capped
//! ([`MAX_STORE_BYTES`], [`MAX_TASKS`]); the oldest tasks are removed to make room for each
//! step. The task being written is never removed.
//!
//! Review H10 (2026-12-17): Settings › Data lists and cleans up the store only when it is an
//! ordinary folder directly inside the data folder, never a link or junction that leads
//! elsewhere ([`check_store_dir`]). A store the owner linked elsewhere still saves copies, so
//! Undo keeps working, and pruning there works the same narrow way. Entries that are links are
//! left alone, a record is read with a size cap, and a task folder is removed file by file
//! (only the names this store writes, never following a link, each after re-checking the store
//! and the folder), then removed only if that left it empty.
//!
//! Final review F6/F11 (2026-12-17): automatic pruning deletes only tasks whose ownership is
//! proved: a readable, well-formed record naming its own folder, with no write in progress.
//! Only the files that record names go. Unknown folders are kept (they still count towards the
//! limit). In a linked store with anything it can't prove, nothing is pruned and the change is
//! refused with an "out of room for Undo" message. Settings cleanup deletes a task only while
//! its identity (record bytes and file list) is the one shown in the dialog.

use observatory_chats::{is_valid_chat_id, is_valid_message_id, now_iso};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// The most the store may hold (all tasks together).
pub const MAX_STORE_BYTES: u64 = 256 * 1024 * 1024;
/// The most tasks kept.
pub const MAX_TASKS: usize = 300;
/// The most steps one task records.
pub const MAX_STEPS: usize = 200;
/// H10: the largest task record read (200 steps of paths and hashes need far less).
pub const MAX_RECORD_BYTES: u64 = 4 * 1024 * 1024;

/// Review H10: what one of Observatory's own stores (`what`, for messages: "Undo records")
/// is on disk. `Linked` carries the reason it can't be cleaned up from Settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StoreDir {
    /// It doesn't exist yet.
    Missing,
    /// An ordinary folder directly inside the data folder, at this real path.
    Ordinary(PathBuf),
    /// A folder reached through a link or junction (on it or further up), at this real path.
    Linked(PathBuf, String),
}

/// Review H10: inspects a store folder without trusting a link. `Err` when it can't be read
/// or isn't a folder at all.
pub(crate) fn inspect_store_dir(dir: &Path, what: &str) -> Result<StoreDir, String> {
    let meta = match std::fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(StoreDir::Missing),
        Err(e) => {
            return Err(format!(
                "Observatory couldn’t read its {what} folder ({e}), so it can’t say what is kept there. Nothing was deleted."
            ));
        }
    };
    let elsewhere = || {
        let undo = if what == "Undo records" {
            " Undo still works: copies are saved there, and only the oldest of Observatory’s own files are removed to make room."
        } else {
            ""
        };
        format!(
            "Observatory’s {what} folder is a link, a junction or not a folder, so it could lead somewhere else. Observatory won’t list or delete anything in it from Settings, so nothing was deleted.{undo} To clean it up here, replace it with an ordinary folder, then restart Observatory: {}",
            dir.display()
        )
    };
    let check_failed = |e: std::io::Error| {
        format!("Observatory couldn’t check its {what} folder ({e}). Nothing was deleted.")
    };
    if crate::win_fs::is_link(&meta) {
        // A link: usable as a folder only when it leads to one.
        return match std::fs::metadata(dir) {
            Ok(target) if target.is_dir() => std::fs::canonicalize(dir)
                .map(|real| StoreDir::Linked(real, elsewhere()))
                .map_err(check_failed),
            Ok(_) => Err(elsewhere()),
            Err(e) => Err(check_failed(e)),
        };
    }
    if !meta.is_dir() {
        return Err(elsewhere());
    }
    // A link further up (between the data folder and the store) shows as a different path.
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
        return Err(elsewhere());
    };
    let same_name = |real: &Path| {
        real.file_name().is_some_and(|n| {
            if cfg!(windows) {
                n.to_string_lossy()
                    .eq_ignore_ascii_case(&name.to_string_lossy())
            } else {
                n == name
            }
        })
    };
    match (std::fs::canonicalize(dir), std::fs::canonicalize(parent)) {
        (Ok(real), Ok(parent)) if real.parent() == Some(&parent) && same_name(&real) => {
            Ok(StoreDir::Ordinary(real))
        }
        (Ok(real), Ok(_)) => Ok(StoreDir::Linked(real, elsewhere())),
        (Err(e), _) | (_, Err(e)) => Err(check_failed(e)),
    }
}

/// Review H10: whether `dir` is safe to list and delete in from Settings: an ordinary folder
/// directly inside the data folder. `Ok(false)`: it doesn't exist yet; a linked one is `Err`.
pub(crate) fn check_store_dir(dir: &Path, what: &str) -> Result<bool, String> {
    match inspect_store_dir(dir, what)? {
        StoreDir::Missing => Ok(false),
        StoreDir::Ordinary(_) => Ok(true),
        StoreDir::Linked(_, problem) => Err(problem),
    }
}

/// One task for pruning: (created at, task id, bytes, the files its record owns; `None` when
/// its ownership isn't proved or a write is in progress, so pruning never deletes it).
type AgedTask = (String, String, u64, Option<Vec<String>>);

/// F6: the files a well-formed record names in its own folder: the record, its temporary
/// name, and each step's snapshots.
fn own_files(t: &Task) -> Vec<String> {
    let mut names = vec!["task.json".to_owned(), "task.json.tmp".to_owned()];
    for s in &t.steps {
        names.push(format!("{}.before", s.step));
        names.push(format!("{}.after", s.step));
    }
    names
}

/// F6: a record this store wrote for the folder `name`: it names that folder, a valid chat,
/// and every snapshot it points to has the store's own name for its step.
fn is_own_record(t: &Task, name: &str) -> bool {
    t.task == name
        && is_valid_chat_id(&t.chat)
        && !t.created_at.is_empty()
        && t.steps.iter().all(|s| {
            s.step > 0
                && s.before
                    .as_ref()
                    .is_none_or(|b| *b == format!("{}.before", s.step))
        })
}

/// What removing one task folder did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// The folder is gone.
    Gone,
    /// Some files went, but the folder is still there.
    Partial,
    /// Nothing was removed.
    Untouched,
}

/// The store as it was when its tasks were listed: its real path, and whether it was reached
/// through a link. Every removal re-checks both (review 2026-12-17).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Anchor {
    real: PathBuf,
    linked: bool,
}

/// An ordinary file or folder, never a link (from `symlink_metadata`).
fn real(meta: &std::fs::Metadata) -> bool {
    !crate::win_fs::is_link(meta)
}

/// The file names this store writes in a task folder.
fn is_store_file(name: &str) -> bool {
    name == "task.json"
        || name == "task.json.tmp"
        || name
            .strip_suffix(".before")
            .or_else(|| name.strip_suffix(".after"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// A task record, read through no link and with [`MAX_RECORD_BYTES`]. `Ok(None)`: none there.
fn read_record_file(file: &Path) -> Result<Option<Vec<u8>>, String> {
    use std::io::Read;
    match std::fs::symlink_metadata(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_text("read a checkpoint", &e)),
        Ok(meta) if !real(&meta) || !meta.is_file() => {
            return Err("The checkpoint record for this reply isn’t an ordinary file.".to_owned());
        }
        Ok(meta) if meta.len() > MAX_RECORD_BYTES => {
            return Err("The checkpoint record for this reply is too large to read.".to_owned());
        }
        Ok(_) => {}
    }
    let mut bytes = Vec::new();
    match std::fs::File::open(file) {
        Ok(f) => f
            .take(MAX_RECORD_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| io_text("read a checkpoint", &e))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_text("read a checkpoint", &e)),
    };
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err("The checkpoint record for this reply is too large to read.".to_owned());
    }
    Ok(Some(bytes))
}

/// What one step did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepKind {
    /// An existing file's content was replaced (`before` holds the old content).
    Modify,
    /// A new file was created.
    Create,
    /// A new folder was created.
    Mkdir,
    /// A file was deleted (`before` holds its content).
    Delete,
    /// An empty folder was deleted.
    Rmdir,
    /// A file or folder was moved from `path` to `to`.
    Move,
}

impl StepKind {
    pub fn id(self) -> &'static str {
        match self {
            Self::Modify => "modify",
            Self::Create => "create",
            Self::Mkdir => "mkdir",
            Self::Delete => "delete",
            Self::Rmdir => "rmdir",
            Self::Move => "move",
        }
    }
}

/// One recorded step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    /// 1, 2, 3… within the task.
    pub step: u32,
    pub tool: String,
    pub kind: StepKind,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// The workspace folder the step was made in.
    pub root: String,
    /// The item is a folder (moves).
    #[serde(default)]
    pub dir: bool,
    /// SHA-256 of the file before the step (changes, deletions, moved files).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_hash: Option<String>,
    /// SHA-256 of what the step left (changes, new files, moved files).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_hash: Option<String>,
    /// The snapshot file in the task folder (`<n>.before`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// A write started, but completion has not been recorded.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub writing: bool,
    pub at: String,
    #[serde(default)]
    pub undone: bool,
}

impl Step {
    /// The step as the page and the request record show it (no file content).
    pub fn to_json(&self, task: &str) -> serde_json::Value {
        serde_json::json!({
            "task": task,
            "step": self.step,
            "tool": self.tool,
            "kind": self.kind.id(),
            "path": self.path,
            "to": self.to,
            "beforeHash": self.before_hash,
            "afterHash": self.after_hash,
            "snapshot": self.before.is_some(),
            "at": self.at,
            "undone": self.undone,
        })
    }
}

/// One task (a reply's changes).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub chat: String,
    pub task: String,
    pub created_at: String,
    pub steps: Vec<Step>,
}

/// M3: one task as Settings › Data counts it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskSummary {
    pub task: String,
    /// The chat of the reply (`""` when its record can't be read).
    pub chat: String,
    /// Review M6: every workspace folder the reply changed files in, in the order of its first
    /// change there (empty when not known). One reply's record is kept whole, so deleting it
    /// removes Undo in all of them.
    pub roots: Vec<String>,
    pub bytes: u64,
    pub created_at: String,
    /// A write started and its completion was not recorded.
    pub writing: bool,
    /// F6: the record is readable, well-formed and names this folder.
    pub owned: bool,
    /// F11: the record's bytes and the folder's files (names, sizes, times), so a cleanup
    /// deletes only what the dialog was about.
    pub identity: String,
    /// The files the record names (empty when not `owned`).
    own: Vec<String>,
    /// The folder holds only files the record names (and could be listed whole), so pruning
    /// can remove the reply entirely instead of leaving a folder without its record.
    complete: bool,
}

impl TaskSummary {
    /// Listed under `root` (`""`: the records whose folder isn't known).
    pub fn in_root(&self, root: &str) -> bool {
        if root.is_empty() {
            self.roots.is_empty()
        } else {
            self.roots.iter().any(|r| r == root)
        }
    }
}

/// M3/H10: what listing the store found. `problem` when the list is incomplete (some entries
/// couldn't be read) or the store couldn't be listed at all (`unreadable`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scan {
    pub tasks: Vec<TaskSummary>,
    pub unreadable: bool,
    pub problem: Option<String>,
    /// Where the listed tasks really are (none when nothing could be listed).
    anchor: Option<Anchor>,
}

/// M3: what [`CheckpointStore::remove_tasks`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    pub tasks: u64,
    pub bytes: u64,
    pub kept_writing: u64,
    /// Records that changed while the dialog was open (a new folder, a new write, or replaced
    /// by different content under the same name): kept.
    pub changed: u64,
    /// Nothing could be removed.
    pub failed: u64,
    /// Some files went but others were left (Undo for that reply is gone).
    pub partial: u64,
}

/// SHA-256 as lower-case hex.
pub fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The store, one per app.
pub struct CheckpointStore {
    root: PathBuf,
    max_bytes: u64,
    max_tasks: usize,
    lock: Mutex<()>,
    /// How many records [`Self::task`] has read (tests).
    #[cfg(test)]
    reads: std::sync::atomic::AtomicUsize,
}

fn io_text(what: &str, e: &std::io::Error) -> String {
    format!("Could not {what} in Observatory's checkpoint store: {e}")
}

impl CheckpointStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            max_bytes: MAX_STORE_BYTES,
            max_tasks: MAX_TASKS,
            lock: Mutex::new(()),
            #[cfg(test)]
            reads: Default::default(),
        }
    }

    /// Smaller limits (tests).
    #[cfg(test)]
    pub fn with_limits(mut self, max_bytes: u64, max_tasks: usize) -> Self {
        self.max_bytes = max_bytes;
        self.max_tasks = max_tasks;
        self
    }

    #[cfg(test)]
    pub fn records_read(&self) -> usize {
        self.reads.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The store's folder (`<data>/checkpoints`).
    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    fn guard(&self) -> MutexGuard<'_, ()> {
        self.lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn task_dir(&self, task: &str) -> Result<PathBuf, String> {
        if !is_valid_message_id(task) {
            return Err("Invalid task id".to_owned());
        }
        Ok(self.root.join(task))
    }

    /// The task, or `None` when nothing was recorded for it.
    pub fn task(&self, task: &str) -> Result<Option<Task>, String> {
        let _g = self.guard();
        #[cfg(test)]
        self.reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.read_task(task)
    }

    fn read_task(&self, task: &str) -> Result<Option<Task>, String> {
        let file = self.task_dir(task)?.join("task.json");
        match read_record_file(&file)? {
            Some(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| format!("The checkpoint record for this reply is damaged: {e}")),
            None => Ok(None),
        }
    }

    /// Review 2026-12-17: whether the store and `dir` are still as they were listed (the
    /// store at the same real path, still ordinary or still the same link; `dir` an ordinary
    /// folder directly in it). Checked immediately before each removal, so a link swapped in
    /// part-way is caught.
    fn still_anchored(&self, anchor: &Anchor, dir: &Path) -> bool {
        let store = match inspect_store_dir(&self.root, "Undo records") {
            Ok(StoreDir::Ordinary(real)) => !anchor.linked && real == anchor.real,
            Ok(StoreDir::Linked(real, _)) => anchor.linked && real == anchor.real,
            _ => false,
        };
        store
            && std::fs::symlink_metadata(dir).is_ok_and(|m| real(&m) && m.is_dir())
            && std::fs::canonicalize(dir).is_ok_and(|d| d.parent() == Some(anchor.real.as_path()))
    }

    /// H10: removes one task folder without following a link: only the files this store
    /// writes (each removed only while [`Self::still_anchored`]), then the folder if that left
    /// it empty. Never recursive. F6: with `only`, just those names (the files a proved record
    /// owns).
    fn remove_task_dir(&self, anchor: &Anchor, task: &str, only: Option<&[String]>) -> Outcome {
        let Ok(dir) = self.task_dir(task) else {
            return Outcome::Untouched;
        };
        match std::fs::symlink_metadata(&dir) {
            Ok(meta) if real(&meta) && meta.is_dir() => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Outcome::Gone,
            _ => return Outcome::Untouched,
        }
        let mut removed = false;
        let left = |removed: bool| {
            if removed {
                Outcome::Partial
            } else {
                Outcome::Untouched
            }
        };
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !is_store_file(&name) || only.is_some_and(|only| !only.contains(&name)) {
                    continue;
                }
                let ordinary_file =
                    std::fs::symlink_metadata(e.path()).is_ok_and(|m| real(&m) && m.is_file());
                if !ordinary_file {
                    continue;
                }
                if !self.still_anchored(anchor, &dir) {
                    return left(removed);
                }
                if std::fs::remove_file(dir.join(&name)).is_ok() {
                    removed = true;
                }
            }
        }
        if !self.still_anchored(anchor, &dir) {
            return left(removed);
        }
        match std::fs::remove_dir(&dir) {
            Ok(()) => Outcome::Gone,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Outcome::Gone,
            Err(_) => left(removed),
        }
    }

    fn write_task(&self, t: &Task) -> Result<(), String> {
        let body = serde_json::to_vec_pretty(t).map_err(|e| e.to_string())?;
        self.write_record(&t.task, &body)
    }

    fn write_record(&self, task: &str, body: &[u8]) -> Result<(), String> {
        let dir = self.task_dir(task)?;
        std::fs::create_dir_all(&dir).map_err(|e| io_text("make a folder", &e))?;
        // Written whole to a temporary name, then renamed over the old record.
        let tmp = dir.join("task.json.tmp");
        std::fs::write(&tmp, body).map_err(|e| io_text("write a checkpoint", &e))?;
        std::fs::rename(&tmp, dir.join("task.json")).map_err(|e| io_text("write a checkpoint", &e))
    }

    /// Records a step before it is made, with the content it will replace (`before`), and
    /// returns its number.
    pub fn begin_step(
        &self,
        chat: &str,
        task: &str,
        step: Step,
        before: Option<&[u8]>,
    ) -> Result<u32, String> {
        self.record_step(chat, task, step, before, None)
    }

    /// Records both sides of a write so undo can recognise an interrupted write.
    pub fn begin_write(
        &self,
        chat: &str,
        task: &str,
        step: Step,
        before: Option<&[u8]>,
        after: &[u8],
    ) -> Result<u32, String> {
        self.record_step(chat, task, step, before, Some(after))
    }

    fn record_step(
        &self,
        chat: &str,
        task: &str,
        mut step: Step,
        before: Option<&[u8]>,
        after: Option<&[u8]>,
    ) -> Result<u32, String> {
        if !is_valid_chat_id(chat) {
            return Err("Invalid chat id".to_owned());
        }
        let _g = self.guard();
        let mut t = self.read_task(task)?.unwrap_or_else(|| Task {
            chat: chat.to_owned(),
            task: task.to_owned(),
            created_at: now_iso(),
            steps: Vec::new(),
        });
        if t.chat != chat {
            return Err("That reply belongs to another chat.".to_owned());
        }
        if t.steps.len() >= MAX_STEPS {
            return Err(format!(
                "This reply already made {MAX_STEPS} changes, the most one reply may make."
            ));
        }
        let n = t.steps.iter().map(|s| s.step).max().unwrap_or(0) + 1;
        step.step = n;
        if step.at.is_empty() {
            step.at = now_iso();
        }
        let dir = self.task_dir(task)?;
        let before_name = format!("{n}.before");
        if before.is_some() {
            step.before = Some(before_name.clone());
        }
        step.writing = after.is_some();
        t.steps.push(step);
        let body = serde_json::to_vec_pretty(&t).map_err(|e| e.to_string())?;
        let incoming =
            (body.len() + before.map_or(0, <[u8]>::len) + after.map_or(0, <[u8]>::len)) as u64;
        self.prune(task, incoming)?;
        let snapshots = [
            (dir.join(before_name), before),
            (dir.join(format!("{n}.after")), after),
        ];
        std::fs::create_dir_all(&dir).map_err(|e| io_text("make a folder", &e))?;
        let result = (|| {
            for (path, bytes) in &snapshots {
                if let Some(bytes) = bytes {
                    std::fs::write(path, bytes).map_err(|e| io_text("save file content", &e))?;
                }
            }
            self.write_record(task, &body)
        })();
        if result.is_err() {
            for (path, bytes) in snapshots {
                if bytes.is_some() {
                    let _ = std::fs::remove_file(path);
                }
            }
            let _ = std::fs::remove_file(dir.join("task.json.tmp"));
        }
        result?;
        Ok(n)
    }

    pub fn finish_write(&self, task: &str, n: u32) -> Result<(), String> {
        let _g = self.guard();
        let mut t = self
            .read_task(task)?
            .ok_or("The reply's checkpoint is gone.")?;
        let step = t
            .steps
            .iter_mut()
            .find(|s| s.step == n)
            .ok_or("The write checkpoint is gone.")?;
        step.writing = false;
        self.write_task(&t)?;
        let _ = std::fs::remove_file(self.task_dir(task)?.join(format!("{n}.after")));
        Ok(())
    }

    /// Only a prefix of the intended bytes can come from a write interrupted after truncation.
    pub fn interrupted_write_matches(
        &self,
        task: &str,
        step: &Step,
        bytes: &[u8],
    ) -> Result<bool, String> {
        if !step.writing {
            return Ok(false);
        }
        let path = self.task_dir(task)?.join(format!("{}.after", step.step));
        let intended = std::fs::read(path).map_err(|e| io_text("read an interrupted write", &e))?;
        Ok(step.after_hash.as_deref() == Some(hash(&intended).as_str())
            && intended.starts_with(bytes))
    }

    /// Forgets a step that was recorded but could not be made.
    pub fn cancel_step(&self, task: &str, n: u32) {
        let _g = self.guard();
        if let Ok(Some(mut t)) = self.read_task(task) {
            let Some(s) = t.steps.iter().find(|s| s.step == n).cloned() else {
                return;
            };
            let own = own_files(&t);
            t.steps.retain(|s| s.step != n);
            if t.steps.is_empty() {
                if let Some(anchor) = self.read_summaries(true).anchor {
                    self.remove_task_dir(&anchor, task, Some(&own));
                }
            } else if self.write_task(&t).is_ok()
                && let Ok(dir) = self.task_dir(task)
            {
                if let Some(b) = s.before {
                    let _ = std::fs::remove_file(dir.join(b));
                }
                let _ = std::fs::remove_file(dir.join(format!("{n}.after")));
            }
        }
    }

    /// The content saved before step `n`.
    pub fn before_bytes(&self, task: &str, step: &Step) -> Result<Vec<u8>, String> {
        let name = step
            .before
            .as_ref()
            .ok_or_else(|| "No content was saved for this step.".to_owned())?;
        let path = self.task_dir(task)?.join(name);
        let bytes = std::fs::read(&path).map_err(|e| io_text("read a saved file", &e))?;
        // A checkpoint changed on disk is never written back into a project.
        if step.before_hash.as_deref() != Some(hash(&bytes).as_str()) {
            return Err(
                "The saved copy of this file was changed on disk, so it can't be used to undo."
                    .to_owned(),
            );
        }
        Ok(bytes)
    }

    /// Marks steps as undone.
    pub fn mark_undone(&self, task: &str, steps: &[u32]) -> Result<(), String> {
        let _g = self.guard();
        let Some(mut t) = self.read_task(task)? else {
            return Ok(());
        };
        for s in &mut t.steps {
            if steps.contains(&s.step) {
                s.undone = true;
                s.writing = false;
            }
        }
        self.write_task(&t)?;
        let dir = self.task_dir(task)?;
        for n in steps {
            let _ = std::fs::remove_file(dir.join(format!("{n}.after")));
        }
        Ok(())
    }

    /// Bytes and tasks in the store, oldest task first, where they are, and whether every
    /// entry was proved to be the store's own (F6). Review 2026-12-17: a store the owner linked
    /// elsewhere is used too, so Undo keeps working.
    fn tasks_by_age(&self) -> Result<(Vec<AgedTask>, Option<Anchor>, bool), String> {
        let scan = self.read_summaries(true);
        if scan.unreadable {
            return Err(scan.problem.unwrap_or_default());
        }
        let all_proved = scan.problem.is_none() && scan.tasks.iter().all(|t| t.owned);
        let mut out: Vec<AgedTask> = scan
            .tasks
            .into_iter()
            .map(|t| {
                // A folder that also holds files its record doesn't name is kept whole: pruning
                // it would delete the record and its Undo but free nothing for certain.
                let own = (t.owned && !t.writing && t.complete).then_some(t.own);
                (t.created_at, t.task, t.bytes, own)
            })
            .collect();
        out.sort();
        Ok((out, scan.anchor, all_proved))
    }

    /// Removes the oldest tasks (never `keep`) until the new record and snapshots fit.
    ///
    /// F6: only tasks whose record proves they are this store's own, with no write in
    /// progress, and only the files that record names. Anything else stays and still counts.
    /// In a linked store nothing is removed unless every entry is proved.
    fn prune(&self, keep: &str, incoming: u64) -> Result<(), String> {
        let (tasks, anchor, all_proved) = self.tasks_by_age()?;
        let kept = tasks.iter().find(|t| t.1 == keep);
        let unknown = tasks
            .iter()
            .filter(|t| t.1 != keep && t.3.is_none())
            .count();
        let linked = anchor.as_ref().is_some_and(|a| a.linked);
        let full = |linked_refused: bool| {
            let mut text = "There isn’t room to save this change’s checkpoint, so it wasn’t made: Undo records are full.".to_owned();
            if linked_refused {
                text.push_str(&format!(
                    " The Undo records folder is a link or junction and holds items Observatory can’t confirm it wrote, so it deletes nothing there to make room. Delete old Undo records there yourself, or replace the link with an ordinary folder and restart Observatory: {}",
                    self.root.display()
                ));
            } else if unknown > 0 {
                text.push_str(&format!(
                    " {unknown} {} in the store {} Observatory can’t confirm it wrote, or {} still being saved, so {} kept. Settings › Data can delete {}.",
                    if unknown == 1 { "entry" } else { "entries" },
                    if unknown == 1 { "is one" } else { "are ones" },
                    if unknown == 1 { "is" } else { "are" },
                    if unknown == 1 { "it was" } else { "they were" },
                    if unknown == 1 { "it" } else { "them" },
                ));
            }
            text
        };
        if kept.map_or(0, |t| t.2).saturating_add(incoming) > self.max_bytes || self.max_tasks == 0
        {
            return Err(
                "There isn’t room to save this change’s checkpoint: it is larger than the Undo records limit, so it wasn’t made."
                    .to_owned(),
            );
        }
        let mut total: u64 = tasks.iter().map(|t| t.2).sum();
        let mut count = tasks.len() + usize::from(kept.is_none());
        let fits = |count: usize, total: u64| {
            count <= self.max_tasks && total.saturating_add(incoming) <= self.max_bytes
        };
        if fits(count, total) {
            return Ok(());
        }
        if linked && !all_proved {
            return Err(full(true));
        }
        for (_, name, bytes, own) in tasks {
            if fits(count, total) {
                break;
            }
            let Some(own) = own.filter(|_| name != keep) else {
                continue;
            };
            let Some(anchor) = anchor.as_ref() else {
                break;
            };
            if self.remove_task_dir(anchor, &name, Some(&own)) == Outcome::Gone {
                total = total.saturating_sub(bytes);
                count -= 1;
            }
        }
        if !fits(count, total) {
            return Err(full(false));
        }
        Ok(())
    }

    /// M3: every task as Settings › Data lists it (no file content), oldest first, under every
    /// workspace folder it changed (M6).
    /// A store reached through a link is refused here (`unreadable`, with why), so Settings
    /// never lists or cleans it up.
    pub fn summaries(&self) -> Scan {
        let _g = self.guard();
        self.read_summaries(false)
    }

    /// `linked_ok`: also list a store reached through a link (for saving and pruning only).
    fn read_summaries(&self, linked_ok: bool) -> Scan {
        let mut scan = Scan::default();
        let anchor = match inspect_store_dir(&self.root, "Undo records") {
            Ok(StoreDir::Ordinary(real)) => Anchor {
                real,
                linked: false,
            },
            Ok(StoreDir::Linked(real, _)) if linked_ok => Anchor { real, linked: true },
            Ok(StoreDir::Missing) => return scan,
            Ok(StoreDir::Linked(_, problem)) | Err(problem) => {
                scan.unreadable = true;
                scan.problem = Some(problem);
                return scan;
            }
        };
        scan.anchor = Some(anchor);
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) => {
                scan.unreadable = true;
                scan.problem = Some(format!(
                    "Observatory couldn’t list its Undo records ({e}), so their size isn’t known. Nothing was deleted."
                ));
                return scan;
            }
        };
        let mut skipped = 0u64;
        for e in entries {
            let Ok(e) = e else {
                skipped += 1;
                continue;
            };
            let name = e.file_name().to_string_lossy().into_owned();
            if !is_valid_message_id(&name) {
                continue;
            }
            let dir = e.path();
            // Never into a link, whatever it points to.
            match std::fs::symlink_metadata(&dir) {
                Ok(meta) if real(&meta) && meta.is_dir() => {}
                _ => {
                    skipped += 1;
                    continue;
                }
            }
            let mut bytes = 0;
            // F11: every file's name, size and time, so a replacement is told apart.
            let mut listed: Vec<String> = Vec::new();
            let mut names: Vec<String> = Vec::new();
            let skipped_before = skipped;
            match std::fs::read_dir(&dir) {
                Ok(files) => {
                    for f in files {
                        let Ok(f) = f else {
                            skipped += 1;
                            continue;
                        };
                        match std::fs::symlink_metadata(f.path()) {
                            Ok(m) => {
                                if real(&m) && m.is_file() {
                                    bytes += m.len();
                                }
                                names.push(f.file_name().to_string_lossy().into_owned());
                                let at = m
                                    .modified()
                                    .ok()
                                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                    .map_or(0, |d| d.as_nanos());
                                listed.push(format!(
                                    "{}\0{}\0{}\0{at}",
                                    f.file_name().to_string_lossy(),
                                    m.is_file(),
                                    m.len()
                                ));
                            }
                            Err(_) => skipped += 1,
                        }
                    }
                }
                Err(_) => skipped += 1,
            }
            listed.sort();
            let record = read_record_file(&dir.join("task.json")).ok().flatten();
            let identity = {
                let mut h = Sha256::new();
                h.update(record.as_deref().map_or(&b"no record"[..], |b| b));
                for l in &listed {
                    h.update(b"\n");
                    h.update(l.as_bytes());
                }
                h.finalize().iter().map(|b| format!("{b:02x}")).collect()
            };
            let task = record.and_then(|b| serde_json::from_slice::<Task>(&b).ok());
            let owned = task.as_ref().is_some_and(|t| is_own_record(t, &name));
            let own = task
                .as_ref()
                .filter(|_| owned)
                .map(own_files)
                .unwrap_or_default();
            let complete = skipped == skipped_before && names.iter().all(|n| own.contains(n));
            let mut roots: Vec<String> = Vec::new();
            for step in task.iter().flat_map(|t| &t.steps) {
                if !step.root.is_empty() && !roots.contains(&step.root) {
                    roots.push(step.root.clone());
                }
            }
            scan.tasks.push(TaskSummary {
                chat: task.as_ref().map(|t| t.chat.clone()).unwrap_or_default(),
                roots,
                writing: task
                    .as_ref()
                    .is_some_and(|t| t.steps.iter().any(|s| s.writing)),
                created_at: task.map(|t| t.created_at).unwrap_or_default(),
                task: name,
                bytes,
                owned,
                identity,
                own,
                complete,
            });
        }
        if skipped > 0 {
            scan.problem = Some(format!(
                "{skipped} {} in the Undo records couldn’t be read or {} a link, so this list may be incomplete and the sizes low. Links are never followed or deleted.",
                if skipped == 1 { "item" } else { "items" },
                if skipped == 1 { "is" } else { "are" },
            ));
        }
        scan.tasks
            .sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.task.cmp(&b.task)));
        scan
    }

    /// M3/M6: removes the tasks the owner was shown and confirmed, each only while it is as it
    /// was shown (the same folders, and a write in progress only when it was shown as
    /// interrupted). A task created since is never in `shown`. H10: nothing is removed when the
    /// store isn't an ordinary folder in the data folder. F11: a task replaced under the same
    /// name (different record bytes or files) counts as changed and is kept; one only partly
    /// removed is counted as partial.
    pub fn remove_tasks(&self, shown: &[TaskSummary]) -> Result<Removed, String> {
        let _g = self.guard();
        let scan = self.read_summaries(false);
        if scan.unreadable {
            return Err(scan.problem.unwrap_or_default());
        }
        let Some(anchor) = scan.anchor.clone() else {
            return Ok(Removed::default());
        };
        let mut done = Removed::default();
        for was in shown {
            let Some(now) = scan.tasks.iter().find(|t| t.task == was.task) else {
                continue;
            };
            if now.writing && !was.writing {
                done.kept_writing += 1;
            } else if now.roots != was.roots
                || now.writing != was.writing
                || now.identity != was.identity
            {
                done.changed += 1;
            } else {
                // A proved record loses only its own files; an unknown folder (shown as such)
                // only the names this store writes.
                let only = now.owned.then_some(now.own.as_slice());
                match self.remove_task_dir(&anchor, &now.task, only) {
                    Outcome::Gone => {
                        done.tasks += 1;
                        done.bytes += now.bytes;
                    }
                    Outcome::Partial => done.partial += 1,
                    Outcome::Untouched => done.failed += 1,
                }
            }
        }
        Ok(done)
    }

    /// The store's size and task count.
    #[cfg(test)]
    pub fn usage(&self) -> (u64, usize) {
        let _g = self.guard();
        let (tasks, _, _) = self.tasks_by_age().unwrap();
        (tasks.iter().map(|t| t.2).sum(), tasks.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    const CHAT: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";

    fn task_id(n: u8) -> String {
        format!("{:016x}", u64::from(n) + 0x1000)
    }

    fn step(kind: StepKind) -> Step {
        Step {
            step: 0,
            tool: "edit_file".into(),
            kind,
            path: "C:\\p\\a.txt".into(),
            to: None,
            root: "C:\\p".into(),
            dir: false,
            before_hash: None,
            after_hash: Some(hash(b"new")),
            before: None,
            writing: false,
            at: String::new(),
            undone: false,
        }
    }

    #[test]
    fn steps_are_numbered_and_snapshots_kept() {
        let dir = TempDir::new();
        let store = CheckpointStore::new(dir.0.join("checkpoints"));
        let t = task_id(1);
        let mut s = step(StepKind::Modify);
        s.before_hash = Some(hash(b"old"));
        assert_eq!(store.begin_step(CHAT, &t, s, Some(b"old")).unwrap(), 1);
        assert_eq!(
            store
                .begin_step(CHAT, &t, step(StepKind::Create), None)
                .unwrap(),
            2
        );
        let task = store.task(&t).unwrap().unwrap();
        assert_eq!(task.steps.len(), 2);
        assert_eq!(store.before_bytes(&t, &task.steps[0]).unwrap(), b"old");
        store.mark_undone(&t, &[2]).unwrap();
        assert!(store.task(&t).unwrap().unwrap().steps[1].undone);
        store.cancel_step(&t, 1);
        assert_eq!(store.task(&t).unwrap().unwrap().steps.len(), 1);
    }

    #[test]
    fn a_tampered_snapshot_is_never_used() {
        let dir = TempDir::new();
        let store = CheckpointStore::new(dir.0.join("checkpoints"));
        let t = task_id(2);
        let mut s = step(StepKind::Modify);
        s.before_hash = Some(hash(b"old"));
        store.begin_step(CHAT, &t, s, Some(b"old")).unwrap();
        std::fs::write(store.root().join(&t).join("1.before"), b"evil").unwrap();
        let task = store.task(&t).unwrap().unwrap();
        assert!(store.before_bytes(&t, &task.steps[0]).is_err());
    }

    #[test]
    fn bad_ids_are_refused() {
        let dir = TempDir::new();
        let store = CheckpointStore::new(dir.0.join("checkpoints"));
        assert!(
            store
                .begin_step(CHAT, "..\\x", step(StepKind::Create), None)
                .is_err()
        );
        assert!(
            store
                .begin_step("bad", &task_id(3), step(StepKind::Create), None)
                .is_err()
        );
        assert!(store.task("../../etc").is_err());
    }

    #[test]
    fn the_oldest_tasks_are_pruned_and_the_current_one_kept() {
        let dir = TempDir::new();
        let store = CheckpointStore::new(dir.0.join("checkpoints")).with_limits(10_000, 3);
        for n in 1..=5 {
            let mut s = step(StepKind::Modify);
            s.before_hash = Some(hash(&[n; 100]));
            store
                .begin_step(CHAT, &task_id(n), s, Some(&[n; 100]))
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        let (_, count) = store.usage();
        assert_eq!(count, 3);
        assert!(store.task(&task_id(1)).unwrap().is_none());
        assert!(store.task(&task_id(5)).unwrap().is_some());
        // Size: a big snapshot pushes older tasks out.
        let mut s = step(StepKind::Modify);
        s.before_hash = Some(hash(&[9; 9_000]));
        store
            .begin_step(CHAT, &task_id(9), s, Some(&[9; 9_000]))
            .unwrap();
        let (bytes, count) = store.usage();
        assert!(bytes <= 10_000, "{bytes}");
        assert!(count <= 2, "{count}");
        assert!(store.task(&task_id(9)).unwrap().is_some());
    }

    #[test]
    fn every_snapshot_must_fit_even_within_the_current_task() {
        let dir = TempDir::new();
        let store = CheckpointStore::new(dir.0.join("checkpoints")).with_limits(4_000, 3);
        let snapshot = [7; 1_300];
        let mut s = step(StepKind::Modify);
        s.before_hash = Some(hash(&snapshot));

        for n in [1, 2] {
            store
                .begin_step(CHAT, &task_id(n), s.clone(), Some(&snapshot))
                .unwrap();
        }
        assert!(store.task(&task_id(1)).unwrap().is_some());
        store
            .begin_step(CHAT, &task_id(2), s.clone(), Some(&[7; 800]))
            .unwrap();
        assert!(store.task(&task_id(1)).unwrap().is_none());

        let err = store
            .begin_step(CHAT, &task_id(2), s, Some(&snapshot))
            .unwrap_err();
        assert!(err.contains("room to save"), "{err}");
        assert_eq!(store.task(&task_id(2)).unwrap().unwrap().steps.len(), 2);
        assert!(store.usage().0 <= 4_000);
    }

    /// Final review F6: pruning deletes only tasks whose record proves they are the store's
    /// own, never one still being written, and only the files that record names. Unknown
    /// folders still count, so a change that can't fit is refused instead of deleting them.
    #[test]
    fn pruning_deletes_only_proved_records_and_their_own_files() {
        let dir = TempDir::new();
        let store = CheckpointStore::new(dir.0.join("checkpoints")).with_limits(1 << 20, 2);
        let root = store.root().to_owned();
        // No record; a damaged record; a record naming another folder.
        let unknown = |n: u8, record: Option<&str>| {
            let d = root.join(task_id(n));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("1.before"), b"not ours").unwrap();
            if let Some(r) = record {
                std::fs::write(d.join("task.json"), r).unwrap();
            }
            d
        };
        let none = unknown(1, None);
        let damaged = unknown(2, Some("{ not json"));
        let foreign = serde_json::to_string(&Task {
            chat: CHAT.into(),
            task: task_id(99),
            created_at: "2000-01-01T00:00:00Z".into(),
            steps: Vec::new(),
        })
        .unwrap();
        let elsewhere = unknown(3, Some(&foreign));
        let err = store
            .begin_step(CHAT, &task_id(10), step(StepKind::Create), None)
            .unwrap_err();
        assert!(err.contains("Undo records are full"), "{err}");
        assert!(err.contains("3 entries"), "{err}");
        for d in [&none, &damaged, &elsewhere] {
            assert!(d.join("1.before").exists(), "{}", d.display());
        }
        assert!(store.task(&task_id(10)).unwrap().is_none());
        // Room for proved tasks: the oldest proved one goes, with only the files it names.
        std::fs::remove_dir_all(&none).unwrap();
        std::fs::remove_dir_all(&damaged).unwrap();
        store
            .begin_step(CHAT, &task_id(10), step(StepKind::Create), None)
            .unwrap();
        std::fs::write(root.join(task_id(10)).join("7.before"), b"unmatched").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        // A folder that also holds a file its record doesn't name is kept whole: deleting its
        // own files would lose its Undo and free nothing for certain. The change is refused.
        let err = store
            .begin_step(CHAT, &task_id(11), step(StepKind::Create), None)
            .unwrap_err();
        assert!(err.contains("Undo records are full"), "{err}");
        assert!(err.contains("2 entries"), "{err}");
        assert!(
            store.task(&task_id(10)).unwrap().is_some(),
            "its Undo is kept"
        );
        assert!(
            root.join(task_id(10)).join("7.before").exists(),
            "a file its record doesn't name stays"
        );
        assert!(elsewhere.join("1.before").exists());
        // With only proved tasks, the oldest goes and the change is saved.
        std::fs::remove_dir_all(root.join(task_id(10))).unwrap();
        std::fs::remove_dir_all(&elsewhere).unwrap();
        store
            .begin_step(CHAT, &task_id(15), step(StepKind::Create), None)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        store
            .begin_step(CHAT, &task_id(11), step(StepKind::Create), None)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        store
            .begin_step(CHAT, &task_id(16), step(StepKind::Create), None)
            .unwrap();
        assert!(store.task(&task_id(15)).unwrap().is_none(), "oldest proved");
        assert!(store.task(&task_id(11)).unwrap().is_some());
        std::fs::remove_dir_all(root.join(task_id(16))).unwrap();
        // A task with a write in progress is never pruned.
        let mut w = step(StepKind::Modify);
        w.before_hash = Some(hash(b"old"));
        store
            .begin_write(CHAT, &task_id(12), w, Some(b"old"), b"new")
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        store
            .begin_step(CHAT, &task_id(13), step(StepKind::Create), None)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        store
            .begin_step(CHAT, &task_id(14), step(StepKind::Create), None)
            .unwrap();
        assert!(store.task(&task_id(11)).unwrap().is_none(), "oldest proved");
        assert!(store.task(&task_id(12)).unwrap().is_some(), "still writing");
    }

    /// Review 2026-12-17: a junction swapped in after the store was listed is caught right
    /// before the delete, and nothing behind it is removed.
    #[test]
    fn a_store_swapped_for_a_link_after_listing_is_not_deleted_in() {
        let dir = TempDir::new();
        let root = dir.0.join("checkpoints");
        let store = CheckpointStore::new(&root);
        let t = task_id(5);
        store
            .begin_step(CHAT, &t, step(StepKind::Create), None)
            .unwrap();
        let anchor = store.read_summaries(false).anchor.unwrap();
        // The real store moves away; a junction to a look-alike takes its place.
        let elsewhere = dir.0.join("elsewhere");
        std::fs::create_dir_all(elsewhere.join(&t)).unwrap();
        std::fs::write(elsewhere.join(&t).join("task.json"), b"not ours").unwrap();
        std::fs::rename(&root, dir.0.join("moved")).unwrap();
        if !crate::test_support::junction_or_skip(&root, &elsewhere, "a swapped Undo store") {
            return;
        }
        assert_ne!(store.remove_task_dir(&anchor, &t, None), Outcome::Gone);
        assert!(elsewhere.join(&t).join("task.json").exists());
        // A task folder swapped for a link inside the real store is caught the same way.
        // A junction (Windows) goes with remove_dir, a symbolic link (Linux) with remove_file.
        std::fs::remove_dir(&root)
            .or_else(|_| std::fs::remove_file(&root))
            .unwrap();
        std::fs::rename(dir.0.join("moved"), &root).unwrap();
        let anchor = store.read_summaries(false).anchor.unwrap();
        std::fs::rename(root.join(&t), dir.0.join("moved-task")).unwrap();
        if !crate::test_support::junction_or_skip(
            &root.join(&t),
            &elsewhere.join(&t),
            "a swapped task folder",
        ) {
            return;
        }
        assert_ne!(store.remove_task_dir(&anchor, &t, None), Outcome::Gone);
        assert!(elsewhere.join(&t).join("task.json").exists());
    }

    #[test]
    fn a_task_belongs_to_one_chat() {
        let dir = TempDir::new();
        let store = CheckpointStore::new(dir.0.join("checkpoints"));
        let t = task_id(4);
        store
            .begin_step(CHAT, &t, step(StepKind::Create), None)
            .unwrap();
        assert!(
            store
                .begin_step("bbbbbbbbbbbbbbbbbbbbbbbb", &t, step(StepKind::Create), None)
                .is_err()
        );
    }
}
