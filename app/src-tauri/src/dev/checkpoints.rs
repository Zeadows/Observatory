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

use observatory_chats::{is_valid_chat_id, is_valid_message_id, now_iso};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

/// The most the store may hold (all tasks together).
pub const MAX_STORE_BYTES: u64 = 256 * 1024 * 1024;
/// The most tasks kept.
pub const MAX_TASKS: usize = 300;
/// The most steps one task records.
pub const MAX_STEPS: usize = 200;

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
    /// The workspace folder of the task's first step (`""` when not known).
    pub root: String,
    pub bytes: u64,
    pub created_at: String,
    /// A write started and its completion was not recorded.
    pub writing: bool,
}

/// M3: what [`CheckpointStore::remove_for_root`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    pub tasks: u64,
    pub bytes: u64,
    pub kept_writing: u64,
    pub failed: u64,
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
        }
    }

    /// Smaller limits (tests).
    #[cfg(test)]
    pub fn with_limits(mut self, max_bytes: u64, max_tasks: usize) -> Self {
        self.max_bytes = max_bytes;
        self.max_tasks = max_tasks;
        self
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
        self.read_task(task)
    }

    fn read_task(&self, task: &str) -> Result<Option<Task>, String> {
        let file = self.task_dir(task)?.join("task.json");
        match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| format!("The checkpoint record for this reply is damaged: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_text("read a checkpoint", &e)),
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
            t.steps.retain(|s| s.step != n);
            if t.steps.is_empty() {
                if let Ok(dir) = self.task_dir(task) {
                    let _ = std::fs::remove_dir_all(dir);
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

    /// Bytes and tasks in the store, oldest task first.
    fn tasks_by_age(&self) -> Vec<(String, String, u64)> {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !is_valid_message_id(&name) {
                continue;
            }
            let dir = e.path();
            let mut bytes = 0;
            if let Ok(files) = std::fs::read_dir(&dir) {
                for f in files.flatten() {
                    bytes += f.metadata().map_or(0, |m| m.len());
                }
            }
            let created = std::fs::read(dir.join("task.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<Task>(&b).ok())
                .map(|t| t.created_at)
                .unwrap_or_default();
            out.push((created, name, bytes));
        }
        out.sort();
        out
    }

    /// Removes the oldest tasks (never `keep`) until the new record and snapshots fit.
    fn prune(&self, keep: &str, incoming: u64) -> Result<(), String> {
        let tasks = self.tasks_by_age();
        let kept = tasks.iter().find(|t| t.1 == keep);
        let full = || "There isn't room to save this change's checkpoint.".to_owned();
        if kept.map_or(0, |t| t.2).saturating_add(incoming) > self.max_bytes || self.max_tasks == 0
        {
            return Err(full());
        }
        let mut total: u64 = tasks.iter().map(|t| t.2).sum();
        let mut count = tasks.len() + usize::from(kept.is_none());
        for (_, name, bytes) in tasks {
            if count <= self.max_tasks && total.saturating_add(incoming) <= self.max_bytes {
                break;
            }
            if name == keep {
                continue;
            }
            if std::fs::remove_dir_all(self.root.join(&name)).is_ok() {
                total = total.saturating_sub(bytes);
                count -= 1;
            }
        }
        if count > self.max_tasks || total.saturating_add(incoming) > self.max_bytes {
            return Err(full());
        }
        Ok(())
    }

    /// M3: every task as Settings › Data lists it (no file content), oldest first. A task
    /// belongs to the workspace folder of its first step.
    pub fn summaries(&self) -> Vec<TaskSummary> {
        let _g = self.guard();
        self.read_summaries()
    }

    fn read_summaries(&self) -> Vec<TaskSummary> {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !is_valid_message_id(&name) {
                continue;
            }
            let dir = e.path();
            let mut bytes = 0;
            if let Ok(files) = std::fs::read_dir(&dir) {
                for f in files.flatten() {
                    bytes += f.metadata().map_or(0, |m| m.len());
                }
            }
            let task = std::fs::read(dir.join("task.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<Task>(&b).ok());
            out.push(TaskSummary {
                root: task
                    .as_ref()
                    .and_then(|t| t.steps.first())
                    .map(|s| s.root.clone())
                    .unwrap_or_default(),
                writing: task
                    .as_ref()
                    .is_some_and(|t| t.steps.iter().any(|s| s.writing)),
                created_at: task.map(|t| t.created_at).unwrap_or_default(),
                task: name,
                bytes,
            });
        }
        out.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.task.cmp(&b.task)));
        out
    }

    /// M3: removes the tasks `ids` of the workspace folder `root` (`""`: tasks whose folder is
    /// not known), the ones the owner was shown and confirmed. A task created since, or one no
    /// longer in that folder, is never removed. A task with a write still in progress is kept,
    /// so an interrupted write can still be recognised.
    pub fn remove_for_root(&self, root: &str, ids: &[String]) -> Removed {
        let _g = self.guard();
        let mut done = Removed::default();
        for t in self
            .read_summaries()
            .into_iter()
            .filter(|t| t.root == root && ids.contains(&t.task))
        {
            if t.writing {
                done.kept_writing += 1;
            } else if std::fs::remove_dir_all(self.root.join(&t.task)).is_ok() {
                done.tasks += 1;
                done.bytes += t.bytes;
            } else {
                done.failed += 1;
            }
        }
        done
    }

    /// The store's size and task count.
    #[cfg(test)]
    pub fn usage(&self) -> (u64, usize) {
        let _g = self.guard();
        let tasks = self.tasks_by_age();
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
