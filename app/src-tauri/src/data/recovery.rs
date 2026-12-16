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
}

#[derive(Default)]
struct Folder {
    bytes: u64,
    tasks: u64,
    writing: u64,
    oldest: String,
    newest: String,
}

impl Recovery {
    pub fn new(
        checkpoints: Arc<CheckpointStore>,
        vectors: Arc<Cache>,
        settings: Arc<SettingsStore>,
        confirmer: Arc<dyn Confirmer>,
    ) -> Self {
        Self {
            checkpoints,
            vectors,
            settings,
            confirmer,
        }
    }

    /// The workspace folders in the settings now.
    fn workspace_list(&self) -> Vec<String> {
        self.settings
            .get()
            .map(|s| s.allowed_folders().into_iter().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    fn checkpoint_folders(tasks: &[TaskSummary]) -> BTreeMap<String, Folder> {
        let mut by_root: BTreeMap<String, Folder> = BTreeMap::new();
        for t in tasks {
            let f = by_root.entry(t.root.clone()).or_default();
            f.bytes += t.bytes;
            f.tasks += 1;
            f.writing += u64::from(t.writing);
            if f.oldest.is_empty() || (!t.created_at.is_empty() && t.created_at < f.oldest) {
                f.oldest.clone_from(&t.created_at);
            }
            if t.created_at > f.newest {
                f.newest.clone_from(&t.created_at);
            }
        }
        by_root
    }

    /// Sizes per workspace folder of both stores, and what a backup leaves out.
    pub fn inventory(&self) -> Value {
        let listed = self.workspace_list();
        let tasks = self.checkpoints.summaries();
        let by_root = Self::checkpoint_folders(&tasks);
        let checkpoint_rows: Vec<Value> = by_root
            .iter()
            .map(|(root, f)| {
                json!({
                    "folder": root,
                    "known": !root.is_empty(),
                    "inList": listed.contains(root),
                    "bytes": f.bytes,
                    "replies": f.tasks,
                    "writing": f.writing,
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
        let files = self.vectors.vector_files();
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
        json!({
            "checkpoints": {
                "folder": self.checkpoints.root().display().to_string(),
                "bytes": tasks.iter().map(|t| t.bytes).sum::<u64>(),
                "replies": tasks.len(),
                "maxBytes": crate::dev::checkpoints::MAX_STORE_BYTES,
                "maxReplies": crate::dev::checkpoints::MAX_TASKS,
                "workspaces": checkpoint_rows,
            },
            "vectors": {
                "folder": self.vectors.vector_dir().display().to_string(),
                "bytes": files.iter().map(|(_, b)| b).sum::<u64>(),
                "files": files.len(),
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

    /// Deletes the Undo records of one workspace folder (`""`: those whose folder is not
    /// known), after a native confirmation.
    pub fn clean_checkpoints(&self, folder: &str) -> Result<Value, String> {
        let tasks = self.checkpoints.summaries();
        let by_root = Self::checkpoint_folders(&tasks);
        let Some(f) = by_root.get(folder) else {
            return Err("There are no Undo records for that folder now.".to_owned());
        };
        let removable = f.tasks - f.writing;
        if removable == 0 {
            return Err(
                "These Undo records are still being written. Try again when the reply has finished."
                    .to_owned(),
            );
        }
        let shown = if folder.is_empty() {
            UNKNOWN_FOLDER.to_owned()
        } else {
            wrap_dialog_field(folder)
        };
        let what = if removable == 1 {
            "1 reply".to_owned()
        } else {
            format!("{removable} replies")
        };
        self.confirm(&ConfirmPrompt {
            title: "Delete Undo records for this folder?".into(),
            message: format!(
                "Folder:\n{shown}\n\nThe saved copies of files changed by {what} ({}) will be deleted. Undo for those changes will no longer be available. Your project files are not changed.",
                size_text(f.bytes)
            ),
            confirm_label: "Delete Undo records".into(),
        })?;
        let done = self.checkpoints.remove_for_root(folder);
        Ok(json!({
            "replies": done.tasks,
            "bytes": done.bytes,
            "keptWriting": done.kept_writing,
            "failed": done.failed,
        }))
    }

    /// Deletes one folder's search vectors (`id` is the file name from [`Self::inventory`]),
    /// after a native confirmation. They are rebuilt when workspace search needs them.
    pub fn clean_vectors(&self, id: &str) -> Result<Value, String> {
        if !crate::dev::context::is_vector_file_name(id) {
            return Err("That isn't a search vector file.".to_owned());
        }
        let Some((_, bytes)) = self
            .vectors
            .vector_files()
            .into_iter()
            .find(|(name, _)| name == id)
        else {
            return Err("There are no search vectors for that folder now.".to_owned());
        };
        let listed = self.workspace_list();
        let folder = listed
            .iter()
            .chain(self.checkpoints.summaries().iter().map(|t| &t.root))
            .find(|root| !root.is_empty() && Cache::vector_file_for(root) == id)
            .map_or_else(|| UNKNOWN_FOLDER.to_owned(), |f| wrap_dialog_field(f));
        self.confirm(&ConfirmPrompt {
            title: "Delete search vectors for this folder?".into(),
            message: format!(
                "Folder:\n{folder}\n\nThe workspace search vectors ({}) will be deleted. They are rebuilt from your files the next time workspace search needs them. Undo is not affected.",
                size_text(bytes)
            ),
            confirm_label: "Delete search vectors".into(),
        })?;
        let removed = self.vectors.remove_vector_file(id)?;
        Ok(json!({ "bytes": removed }))
    }
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
