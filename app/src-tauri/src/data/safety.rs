//! Settings › Data's safety features behind their commands (S3): back up now, check and stage
//! a restore, and the trash. Independent of Tauri; `data/bridge.rs` wraps it.
//!
//! The service shares the app's one chat store, upload store, settings store, skills store,
//! audit log and trash, so a backup copies each file under the same lock its saves use
//! ([`LiveLocks`]; see `backup.rs` for why that gives a consistent copy).
//!
//! Folders are chosen by the [`FolderPicker`] in Rust (the system dialog in the app) and
//! checked by `picker::check_chosen`; the page never sends a path. The restore remembers the
//! folder it checked, so "Restore" can only stage the backup the owner saw the report for.

use crate::applog::Logger;
use crate::data::backup::{self, FileEntry, StoreLocks};
use crate::data::layout::Store;
use crate::data::manifest;
use crate::data::picker::{ChosenFolders, FolderPicker, Purpose, check_chosen, title_for};
use crate::data::restore;
use crate::data::trash::{self, Trash};
use crate::paths::AppPaths;
use crate::skills::session::SkillAudit;
use crate::skills::store::SkillStore;
use observatory_chats::{ChatStore, SettingsStore, UploadStore};
use serde_json::{Value, json};
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

/// The automatic backup before an import.
pub const PRE_IMPORT_PREFIX: &str = "pre-import";
const KEEP_PRE_IMPORT: usize = 5;

/// Every store the backup copies from, shared with the services that write them.
#[derive(Clone)]
pub struct Stores {
    pub chats: Arc<ChatStore>,
    pub uploads: Arc<UploadStore>,
    pub settings: Arc<SettingsStore>,
    pub skills: Arc<SkillStore>,
    pub audit: Arc<SkillAudit>,
    pub trash: Arc<Trash>,
}

/// Copies each file under its store's lock.
pub struct LiveLocks<'a>(pub &'a Stores);

impl StoreLocks for LiveLocks<'_> {
    fn hold(
        &self,
        store: Store,
        rel: &str,
        copy: &mut dyn FnMut() -> io::Result<FileEntry>,
    ) -> io::Result<FileEntry> {
        let s = self.0;
        match store {
            Store::Chats => match rel
                .strip_prefix("chats/")
                .and_then(|n| n.strip_suffix(".json"))
            {
                Some(id) if observatory_chats::is_valid_chat_id(id) => s
                    .chats
                    .with_chat_lock(id, |_| copy())
                    .map_err(|e| io::Error::other(e.to_string()))?,
                _ => copy(),
            },
            Store::Uploads => s.uploads.with_lock(|_| copy()),
            Store::Settings => s.settings.with_lock(|_| copy()),
            Store::Skills if rel.starts_with("skills-audit") => s.audit.with_lock(copy),
            Store::Skills => s.skills.with_lock(copy),
            // The trash is held for the whole backup; the manifest is written only at start-up.
            Store::Trash | Store::Manifest => copy(),
        }
    }
}

pub struct Safety {
    paths: AppPaths,
    stores: Stores,
    picker: Arc<dyn FolderPicker>,
    chosen: Arc<ChosenFolders>,
    /// The backup folder the last restore check passed, with its manifest's SHA-256 (only that
    /// folder with that content can be staged).
    checked: Mutex<Option<(PathBuf, String)>>,
    /// Where the owner last saved a backup (the dialog starts there).
    last_backup: Mutex<Option<PathBuf>>,
    /// One backup, restore check or staging at a time.
    busy: Mutex<()>,
    log: Option<Arc<Logger>>,
    /// S2b: taking broader permission settings from a backup needs its native confirmation.
    permissions: Arc<crate::permissions::engine::PermissionEngine>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Safety {
    pub fn new(
        paths: &AppPaths,
        stores: Stores,
        picker: Arc<dyn FolderPicker>,
        chosen: Arc<ChosenFolders>,
    ) -> Self {
        Self {
            paths: paths.clone(),
            stores,
            picker,
            chosen,
            checked: Mutex::default(),
            last_backup: Mutex::default(),
            busy: Mutex::default(),
            log: None,
            // Without a window: every permission raise is refused (so they are kept).
            permissions: Arc::new(crate::permissions::engine::PermissionEngine::new(Arc::new(
                crate::permissions::confirm::NoDialog,
            ))),
        }
    }

    /// The chat service's permission engine (its native confirmation, one dialog at a time).
    pub fn with_permissions(
        mut self,
        engine: Arc<crate::permissions::engine::PermissionEngine>,
    ) -> Self {
        self.permissions = engine;
        self
    }

    pub fn with_logger(mut self, log: Arc<Logger>) -> Self {
        self.log = Some(log);
        self
    }

    /// Counts only: no names, paths or content (D19).
    fn info(&self, area: &str, event: &str, fields: &[(&str, crate::applog::Value)]) {
        if let Some(log) = &self.log {
            log.info(area, event, fields);
        }
    }

    fn try_busy(&self) -> Result<std::sync::MutexGuard<'_, ()>, String> {
        self.busy.try_lock().map_err(|_| {
            "A backup or restore is already running. Wait for it to finish.".to_owned()
        })
    }

    fn choose(&self, purpose: Purpose, start: Option<PathBuf>) -> Result<Option<PathBuf>, String> {
        let Some(picked) = self
            .picker
            .pick(purpose, title_for(purpose), start.as_deref())
        else {
            return Ok(None);
        };
        let ok = check_chosen(
            &picked,
            purpose,
            &self.paths.data,
            &self.paths.exports,
            &self.paths.backups,
        )?;
        Ok(Some(ok))
    }

    /// What Settings › Data shows before anything is pressed.
    pub fn status(&self) -> Value {
        json!({
            "automaticBackups": self.paths.backups.display().to_string(),
            "pendingRestore": restore::pending(&self.paths),
            "trashDays": trash::RETENTION_DAYS,
            "emptyConfirm": trash::EMPTY_CONFIRM,
        })
    }

    /// Writes a backup of the current state into `parent` (holding the trash for the whole
    /// run) and verifies it.
    fn write_backup(
        &self,
        parent: &std::path::Path,
        name: &str,
        kind: &str,
    ) -> Result<backup::Written, String> {
        let _trash = self.stores.trash.hold();
        backup::write(
            &self.paths.data,
            parent,
            name,
            kind,
            &manifest::current(&self.paths),
            &LiveLocks(&self.stores),
        )
    }

    /// "Back up now…": the owner picks a folder; a dated backup folder is written and verified
    /// there. `{ cancelled: true }` when the dialog was cancelled.
    pub fn backup_now(&self) -> Result<Value, String> {
        let _busy = self.try_busy()?;
        let start = lock(&self.last_backup).clone();
        let Some(parent) = self.choose(Purpose::Backup, start)? else {
            return Ok(json!({ "cancelled": true }));
        };
        let name = format!("{}-{}", backup::MANUAL_PREFIX, backup::stamp_now());
        // S8a: the time of this backup, for the backup reminder (only the time, never the
        // folder). Written before the copy, so the backup holds the same settings as the data
        // folder, and put back as it was if the backup fails. A settings file that can't be
        // saved (read-only, from a newer version) only means no reminder.
        let key = observatory_chats::LAST_BACKUP_AT;
        let before = self
            .stores
            .settings
            .get()
            .ok()
            .and_then(|s| s.get(key).cloned());
        let _ = self.stores.settings.update(|s| {
            s.set(key, observatory_chats::now_iso());
        });
        let written = match self.write_backup(&parent, &name, "manual") {
            Ok(w) => w,
            Err(e) => {
                let _ = self.stores.settings.update(|s| {
                    s.set(
                        key,
                        before.clone().unwrap_or(observatory_chats::JsonValue::Null),
                    );
                });
                return Err(e);
            }
        };
        *lock(&self.last_backup) = Some(parent.clone());
        self.chosen.add(&parent);
        self.info(
            "backup",
            "written and verified",
            &[
                ("files", written.counts.files.into()),
                ("bytes", written.counts.bytes.into()),
            ],
        );
        Ok(serde_json::to_value(written).unwrap_or(Value::Null))
    }

    /// The automatic backup before an import, in the backups folder. Returns its folder name.
    pub fn backup_before_import(&self) -> Result<backup::Written, String> {
        let name = format!("{PRE_IMPORT_PREFIX}-{}", backup::stamp_now());
        let written = self.write_backup(&self.paths.backups, &name, PRE_IMPORT_PREFIX)?;
        backup::prune(&self.paths.backups, PRE_IMPORT_PREFIX, KEEP_PRE_IMPORT);
        Ok(written)
    }

    /// "Restore from backup…": the owner picks a backup folder; it is checked completely and
    /// compared with the data here (a dry run; nothing is written).
    pub fn restore_check(&self) -> Result<Value, String> {
        let _busy = self.try_busy()?;
        let start = lock(&self.last_backup)
            .clone()
            .or_else(|| Some(self.paths.backups.clone()));
        let Some(folder) = self.choose(Purpose::Restore, start)? else {
            return Ok(json!({ "cancelled": true }));
        };
        *lock(&self.checked) = None;
        let (checked, report) = restore::dry_run(&self.paths, &folder)?;
        *lock(&self.checked) = Some((folder.clone(), checked.manifest_sha256));
        self.chosen.add(&folder);
        Ok(report)
    }

    /// Stages the backup the last check passed, for the next start. `seen` is the
    /// `manifestSha256` of the report the owner confirmed; it must be the last check's, and the
    /// backup is checked again and must still match it.
    pub fn restore_stage(&self, seen: &str) -> Result<Value, String> {
        let _busy = self.try_busy()?;
        let (folder, hash) = lock(&self.checked)
            .clone()
            .ok_or("Check a backup first: choose Restore from backup… again.")?;
        if hash != seen {
            return Err(
                "The report shown is not from the last check. Choose Restore from backup… again."
                    .to_owned(),
            );
        }
        let checked = backup::check(
            &folder,
            &backup::CheckOptions {
                allow_partial: false,
                known: manifest::known(),
            },
        )
        .map_err(|e| format!("The backup no longer checks out: {e}"))?;
        // S2b: broader permission settings in the backup need the native confirmation; without
        // a yes the current ones are kept (the rest is restored). Lowering needs none.
        let raises = restore::permission_diff(&self.paths, &checked).raises;
        let (keep, why) = if raises.is_empty() {
            (false, None)
        } else {
            let action =
                crate::permissions::confirm::RaiseAction::RestorePermissions { changes: raises };
            match self.permissions.raise(&action, || Ok(())) {
                Ok(()) => (false, None),
                Err(e) => (true, Some(e)),
            }
        };
        let mut pending = restore::stage_with(&self.paths, &checked, seen, keep)?;
        *lock(&self.checked) = None;
        self.info(
            "restore",
            "staged for the next start",
            &[("keep_permissions", keep.into())],
        );
        if let (Some(why), Some(o)) = (why, pending.as_object_mut()) {
            o.insert("permissionsNote".into(), json!(format!(
                "Your current permission settings will be kept; the backup's broader ones were not restored. {why}"
            )));
        }
        Ok(pending)
    }

    pub fn restore_cancel(&self) -> Result<bool, String> {
        let _busy = self.try_busy()?;
        let had = restore::cancel(&self.paths)?;
        if had {
            self.info("restore", "staged restore cancelled", &[]);
        }
        Ok(had)
    }

    // ---- trash -------------------------------------------------------------------------------

    pub fn trash_list(&self) -> Value {
        let items = self.stores.trash.list();
        json!({ "items": items, "days": trash::RETENTION_DAYS, "folder": self.stores.trash.dir().display().to_string() })
    }

    pub fn trash_restore(&self, id: &str) -> Result<Value, String> {
        let chat_id = self
            .stores
            .trash
            .restore(&self.stores.chats, &self.stores.uploads, id)?;
        Ok(json!({ "chatId": chat_id }))
    }

    pub fn trash_delete(&self, id: &str) -> Result<bool, String> {
        self.stores.trash.delete(id)?;
        Ok(true)
    }

    pub fn trash_restore_all(&self) -> Value {
        let (done, refused) = self
            .stores
            .trash
            .restore_all(&self.stores.chats, &self.stores.uploads);
        json!({ "restored": done.len(), "refused": refused })
    }

    pub fn trash_empty(&self, confirm: &str) -> Result<Value, String> {
        let n = self.stores.trash.empty(confirm)?;
        self.info("trash", "emptied", &[("chats", n.into())]);
        Ok(json!({ "deleted": n }))
    }
}

#[cfg(test)]
#[path = "safety_tests.rs"]
mod tests;
