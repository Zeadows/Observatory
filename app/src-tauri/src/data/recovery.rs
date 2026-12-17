//! Review M3 (2026-12-17): Settings › Data › "Undo records and search vectors".
//!
//! Two stores live beside the chats and are not part of them:
//! - **Undo records** (`<data>/checkpoints`, `dev/checkpoints.rs`): a copy of each file before
//!   the model changed it, so the change can be undone. They hold old file contents. The store
//!   keeps at most 256 MB or 300 replies and removes the oldest first.
//! - **Workspace search vectors** (`<data>/workspace-embeddings`, `dev/context/retrieval.rs`):
//!   numbers derived from a workspace's files for local search. They are rebuilt when needed.
//!
//! Neither is in a backup (`data/layout.rs` is an allow-list), and neither goes to the trash or
//! is deleted with a chat. This page shows their size per workspace folder and deletes them per
//! folder only after a native confirmation that says what is lost. Nothing here deletes
//! anything silently.
//!
//! Review 2026-12-17: both stores are checked to be ordinary folders in the data folder before
//! anything is listed or deleted (H10). A reply that changed several folders is listed under
//! each, and deleting it says which other folders lose Undo (M6). Only replies that can change
//! files count as running (§4), and a record cut off while writing can be removed once its
//! reply has ended, with a plain warning.

use crate::chat::service::RunningTurns;
use crate::dev::checkpoints::{CheckpointStore, TaskSummary};
use crate::dev::context::Cache;
use crate::permissions::confirm::{ConfirmPrompt, Confirmation, Confirmer, wrap_dialog_field};
use observatory_chats::SettingsStore;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Why no cleanup happens without a confirmation window.
pub const NO_DIALOG: &str =
    "Deleting this needs a confirmation window, which can't be shown here. Nothing was deleted.";

/// Why Undo records aren't deleted while a reply may still add to them.
pub const REPLY_RUNNING: &str = "A reply that can change files in this folder is still running. Try again when it has finished. Nothing was deleted.";

/// The page's text for a folder that is no longer (or never was) in the workspace list.
const UNKNOWN_FOLDER: &str = "a folder that is no longer in your workspace list";

/// "12.3 MB", "512 KB", "300 bytes" (dialogs only; the page formats its own numbers).
pub fn size_text(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} bytes")
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / KB / KB)
    } else {
        format!("{:.1} GB", b / KB / KB / KB)
    }
}

pub struct Recovery {
    checkpoints: Arc<CheckpointStore>,
    vectors: Arc<Cache>,
    settings: Arc<SettingsStore>,
    confirmer: Arc<dyn Confirmer>,
    turns: RunningTurns,
}

#[derive(Default)]
struct Folder {
    bytes: u64,
    tasks: u64,
    writing: u64,
    interrupted: u64,
    /// Of `tasks`: replies that also changed files in another folder (M6).
    shared: u64,
    oldest: String,
    newest: String,
}

/// "1 reply", "3 replies".
fn replies_text(n: usize) -> String {
    if n == 1 {
        "1 reply".to_owned()
    } else {
        format!("{n} replies")
    }
}

impl Recovery {
    pub fn new(
        checkpoints: Arc<CheckpointStore>,
        vectors: Arc<Cache>,
        settings: Arc<SettingsStore>,
        confirmer: Arc<dyn Confirmer>,
        turns: RunningTurns,
    ) -> Self {
        Self {
            checkpoints,
            vectors,
            settings,
            confirmer,
            turns,
        }
    }

    /// The workspace folders in the settings now.
    fn workspace_list(&self) -> Vec<String> {
        self.settings
            .get()
            .map(|s| s.allowed_folders().into_iter().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    /// Review §4: a record still marked "writing" whose reply is no longer running was cut off
    /// (Observatory closed or the write failed part way). It is never removed without saying so.
    fn interrupted(&self, t: &TaskSummary) -> bool {
        t.writing && !self.turns.chat_running(&t.chat)
    }

    /// M6: a reply is listed under every folder it changed; its size counts in each row, and
    /// once in the store's total.
    fn checkpoint_folders(&self, tasks: &[TaskSummary]) -> BTreeMap<String, Folder> {
        let mut by_root: BTreeMap<String, Folder> = BTreeMap::new();
        for t in tasks {
            let unknown = [String::new()];
            let roots: &[String] = if t.roots.is_empty() {
                &unknown
            } else {
                &t.roots
            };
            for root in roots {
                let f = by_root.entry(root.clone()).or_default();
                f.bytes += t.bytes;
                f.tasks += 1;
                f.shared += u64::from(t.roots.len() > 1);
                if self.interrupted(t) {
                    f.interrupted += 1;
                } else {
                    f.writing += u64::from(t.writing);
                }
                if f.oldest.is_empty() || (!t.created_at.is_empty() && t.created_at < f.oldest) {
                    f.oldest.clone_from(&t.created_at);
                }
                if t.created_at > f.newest {
                    f.newest.clone_from(&t.created_at);
                }
            }
        }
        by_root
    }

    /// Sizes per workspace folder of both stores, and what a backup leaves out. A store that
    /// couldn't be read says so (`unreadable`, sizes unknown) instead of looking empty; one
    /// read only in part says that too (`problem`).
    pub fn inventory(&self) -> Value {
        let listed = self.workspace_list();
        let scan = self.checkpoints.summaries();
        let tasks = &scan.tasks;
        let by_root = self.checkpoint_folders(tasks);
        let checkpoint_rows: Vec<Value> = by_root
            .iter()
            .map(|(root, f)| {
                json!({
                    "folder": root,
                    "known": !root.is_empty(),
                    "inList": listed.contains(root),
                    "bytes": f.bytes,
                    "replies": f.tasks,
                    "shared": f.shared,
                    "writing": f.writing,
                    "interrupted": f.interrupted,
                    "oldest": (!f.oldest.is_empty()).then_some(&f.oldest),
                    "newest": (!f.newest.is_empty()).then_some(&f.newest),
                })
            })
            .collect();
        // A vector file is named by its folder's hash: match it against every folder known.
        let mut names: BTreeMap<String, String> = BTreeMap::new();
        for root in listed
            .iter()
            .chain(by_root.keys())
            .filter(|r| !r.is_empty())
        {
            names.insert(Cache::vector_file_for(root), root.clone());
        }
        let (files, vectors_problem, vectors_unreadable) = match self.vectors.scan_vector_files() {
            Ok((files, problem)) => (files, problem, false),
            Err(problem) => (Vec::new(), Some(problem), true),
        };
        let vector_rows: Vec<Value> = files
            .iter()
            .map(|(name, bytes)| {
                let folder = names.get(name);
                json!({
                    "id": name,
                    "folder": folder,
                    "inList": folder.is_some_and(|f| listed.contains(f)),
                    "bytes": bytes,
                })
            })
            .collect();
        let known = |unreadable: bool, n: u64| (!unreadable).then_some(n);
        json!({
            "checkpoints": {
                "folder": self.checkpoints.root().display().to_string(),
                "bytes": known(scan.unreadable, tasks.iter().map(|t| t.bytes).sum::<u64>()),
                "replies": known(scan.unreadable, tasks.len() as u64),
                "unreadable": scan.unreadable,
                "problem": scan.problem,
                "maxBytes": crate::dev::checkpoints::MAX_STORE_BYTES,
                "maxReplies": crate::dev::checkpoints::MAX_TASKS,
                "workspaces": checkpoint_rows,
            },
            "vectors": {
                "folder": self.vectors.vector_dir().display().to_string(),
                "bytes": known(vectors_unreadable, files.iter().map(|(_, b)| b).sum::<u64>()),
                "files": known(vectors_unreadable, files.len() as u64),
                "unreadable": vectors_unreadable,
                "problem": vectors_problem,
                "workspaces": vector_rows,
            },
            "inBackups": false,
            "confirmUnavailable": self.confirmer.unavailable().map(|_| NO_DIALOG),
        })
    }

    fn confirm(&self, prompt: &ConfirmPrompt) -> Result<(), String> {
        match self.confirmer.confirm(prompt) {
            Confirmation::Confirmed => Ok(()),
            Confirmation::Declined => Err("Nothing was deleted.".to_owned()),
            Confirmation::Unavailable(_) => Err(NO_DIALOG.to_owned()),
        }
    }

    /// Whether a running reply can change files in any of `roots` (`""` among them: any
    /// running reply that can change files, since records with no folder can't be told apart).
    fn busy(&self, roots: &[String]) -> bool {
        roots.iter().any(|r| self.turns.in_folder(r))
    }

    /// Deletes the Undo records of one workspace folder (`""`: those whose folder is not
    /// known), after a native confirmation.
    ///
    /// Review M6: a reply's record is kept whole, so a reply that also changed other folders
    /// is deleted whole too; the dialog names every one of those folders. Refused while a reply
    /// that can change files in any of them is running (checked before and again after the
    /// dialog). A record still marked as being written is deleted only when its reply has
    /// ended (it was interrupted), and the dialog says so. Only the records counted in the
    /// dialog are deleted, and only as they were shown; any made or changed while it was open
    /// are kept.
    pub fn clean_checkpoints(&self, folder: &str) -> Result<Value, String> {
        // The list first, then the check: a reply that starts after it has no records in it.
        let scan = self.checkpoints.summaries();
        if scan.unreadable {
            return Err(scan.problem.unwrap_or_default());
        }
        let tasks: Vec<TaskSummary> = scan
            .tasks
            .into_iter()
            .filter(|t| t.in_root(folder))
            .collect();
        if tasks.is_empty() {
            return Err("There are no Undo records for that folder now.".to_owned());
        }
        // Every folder these replies changed, this one first.
        let mut roots: Vec<String> = vec![folder.to_owned()];
        for t in &tasks {
            for r in &t.roots {
                if !roots.contains(r) {
                    roots.push(r.clone());
                }
            }
        }
        if self.busy(&roots) {
            return Err(REPLY_RUNNING.to_owned());
        }
        // Still being written by a running reply: kept. Cut off earlier: offered, said plainly.
        let shown: Vec<TaskSummary> = tasks
            .iter()
            .filter(|t| !t.writing || self.interrupted(t))
            .cloned()
            .collect();
        let writing = (tasks.len() - shown.len()) as u64;
        if shown.is_empty() {
            return Err(
                "These Undo records are still being written. Try again when the reply has finished."
                    .to_owned(),
            );
        }
        let bytes: u64 = shown.iter().map(|t| t.bytes).sum();
        let shown_folder = |f: &str| {
            if f.is_empty() {
                UNKNOWN_FOLDER.to_owned()
            } else {
                wrap_dialog_field(f)
            }
        };
        let mut message = format!(
            "Folder:\n{}\n\nThe saved copies of files changed by {} ({}) will be deleted. Undo for those changes will no longer be available. Your project files are not changed.",
            shown_folder(folder),
            replies_text(shown.len()),
            size_text(bytes)
        );
        // Only the records offered for deletion: one kept because it is still being written
        // never adds a folder (review 2026-12-17).
        let others: Vec<&String> = roots
            .iter()
            .skip(1)
            .filter(|r| shown.iter().any(|t| t.roots.contains(r)))
            .collect();
        if !others.is_empty() {
            let shared = shown.iter().filter(|t| t.roots.len() > 1).count();
            let list: Vec<String> = others.iter().map(|f| shown_folder(f)).collect();
            message.push_str(&format!(
                "\n\nOf these, {} also changed files in:\n{}\nA reply’s Undo record is kept whole, so Undo for {} changes in those folders will no longer be available either.",
                replies_text(shared),
                list.join("\n"),
                if shared == 1 { "its" } else { "their" }
            ));
        }
        let interrupted = shown.iter().filter(|t| t.writing).count();
        if interrupted > 0 {
            message.push_str(&format!(
                "\n\n{} stopped while saving a file (Observatory closed or the write failed). {} record is what lets Undo recognise that half-saved file; after deleting it, check the file yourself.",
                replies_text(interrupted),
                if interrupted == 1 { "Its" } else { "Their" }
            ));
        }
        self.confirm(&ConfirmPrompt {
            title: if others.is_empty() {
                "Delete Undo records for this folder?".into()
            } else {
                "Delete Undo records for these folders?".into()
            },
            message,
            confirm_label: "Delete Undo records".into(),
        })?;
        // A reply may have started while the dialog was open.
        if self.busy(&roots) {
            return Err(REPLY_RUNNING.to_owned());
        }
        let done = self.checkpoints.remove_tasks(&shown)?;
        Ok(json!({
            "replies": done.tasks,
            "bytes": done.bytes,
            "keptWriting": writing + done.kept_writing,
            "changed": done.changed,
            "failed": done.failed,
            "partial": done.partial,
            "otherFolders": others,
        }))
    }

    /// Deletes one folder's search vectors (`id` is the file name from [`Self::inventory`]),
    /// after a native confirmation. They are rebuilt when workspace search needs them.
    pub fn clean_vectors(&self, id: &str) -> Result<Value, String> {
        if !crate::dev::context::is_vector_file_name(id) {
            return Err("That isn't a search vector file.".to_owned());
        }
        let (files, _) = self.vectors.scan_vector_files()?;
        let Some((_, bytes)) = files.into_iter().find(|(name, _)| name == id) else {
            return Err("There are no search vectors for that folder now.".to_owned());
        };
        // F11: what the dialog is about; a file saved again meanwhile is kept.
        let Some(identity) = self.vectors.vector_identity(id) else {
            return Err("There are no search vectors for that folder now.".to_owned());
        };
        let listed = self.workspace_list();
        let scan = self.checkpoints.summaries();
        let folder = listed
            .iter()
            .chain(scan.tasks.iter().flat_map(|t| &t.roots))
            .find(|root| !root.is_empty() && Cache::vector_file_for(root) == id)
            .map_or_else(|| UNKNOWN_FOLDER.to_owned(), |f| wrap_dialog_field(f));
        self.confirm(&ConfirmPrompt {
            title: "Delete search vectors for this folder?".into(),
            message: format!(
                "Folder:\n{folder}\n\nThe workspace search vectors ({}) will be deleted. They are rebuilt from your files the next time workspace search needs them, and a search already running in this folder may save them again when it finishes. Undo is not affected.",
                size_text(bytes)
            ),
            confirm_label: "Delete search vectors".into(),
        })?;
        let removed = self.vectors.remove_vector_file(id, Some(identity))?;
        Ok(json!({ "bytes": removed.unwrap_or(0), "removed": removed.is_some() }))
    }
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
