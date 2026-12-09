//! Restore from a backup (S3, owner decision D9): checked first, staged, applied at the next
//! start with an automatic backup of the current data first, and rolled back if anything fails.
//!
//! 1. **Check** ([`dry_run`]): the backup is verified completely (`backup::check`: manifest,
//!    paths, links, extra or missing files, every SHA-256, chat ids) and compared with the data
//!    here: per store, how many files are the same, would be replaced, added or removed, with
//!    the chats named. Nothing is written.
//! 2. **Stage** ([`stage`]): the backup is copied into `<data>/restore/staged/` (same layout,
//!    verified again) and `<data>/restore/pending.json` written. The data in use is untouched.
//!    The check's report carries `manifestSha256` (the backup manifest's SHA-256, which names
//!    every file's hash); staging refuses unless the backup, and then the staged copy, still
//!    have that manifest, so what is staged is exactly what the owner saw. The start-up step
//!    checks the staged copy against the same value in `pending.json`.
//!    [`cancel`] removes both.
//! 3. **Apply** ([`apply_at_start`], at the next start, under the data lock, before any store
//!    opens and before migrations):
//!    - the staged copy is verified once more;
//!    - an automatic backup of the current data goes to `backups/pre-restore-<time>/`;
//!    - `restore/journal.json` records which state entries exist; then each one (`chats`,
//!      `uploads`, `skills`, `trash`, `settings.json`…) is moved into `restore/rollback/`, the
//!      staged ones are moved into place (renames inside the data folder) and every placed file
//!      is checked against the manifest;
//!    - the journal is removed (the commit point), then the rollback copy and the staging.
//!
//!    If any step fails, the rollback copy is put back. If the app is cut off part way, the
//!    journal is still there at the next start and the rollback runs first. Either way the data
//!    is exactly as it was before the restore, and the pre-restore backup exists as well.
//!
//! Logs, exports and the automatic backups are never touched by a restore.

use crate::data::backup::{self, CheckOptions, Checked, NoLocks};
use crate::data::layout::{self, is_state_top, join_rel};
use crate::data::manifest::{self, Notice};
use crate::paths::AppPaths;
use crate::win_fs::is_link;
use observatory_chats::{local_v1, now_iso, write_atomic};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const PRE_RESTORE_PREFIX: &str = "pre-restore";
const KEEP_PRE_RESTORE: usize = 5;
/// How many chats each list in the check's report names.
const LIST_LIMIT: usize = 20;

fn staged_dir(paths: &AppPaths) -> PathBuf {
    paths.restore.join("staged")
}
fn pending_file(paths: &AppPaths) -> PathBuf {
    paths.restore.join("pending.json")
}
fn journal_file(paths: &AppPaths) -> PathBuf {
    paths.restore.join("journal.json")
}
fn rollback_dir(paths: &AppPaths) -> PathBuf {
    paths.restore.join("rollback")
}

fn options() -> CheckOptions {
    CheckOptions {
        allow_partial: false,
        known: manifest::known(),
    }
}

fn chat_title(path: &Path) -> String {
    fs::read(path)
        .ok()
        .and_then(|b| local_v1::decode_chat(&b).ok())
        .map_or_else(|| "(unreadable chat)".to_owned(), |c| c.title().to_owned())
}

/// Checks the backup in `folder` and compares it with the data here. Writes nothing.
pub fn dry_run(paths: &AppPaths, folder: &Path) -> Result<(Checked, Value), String> {
    let checked = backup::check(folder, &options())?;
    let here = layout::collect(&paths.data).map_err(|e| e.to_string())?;
    let here_map: BTreeMap<&str, &layout::Found> =
        here.files.iter().map(|f| (f.rel.as_str(), f)).collect();
    let backup_map: BTreeMap<&str, &backup::FileEntry> = checked
        .manifest
        .files
        .iter()
        .map(|f| (f.path.as_str(), f))
        .collect();
    #[derive(Default)]
    struct Row {
        backup: u64,
        here: u64,
        same: u64,
        replaced: u64,
        added: u64,
        removed: u64,
    }
    let mut rows: BTreeMap<&'static str, Row> = BTreeMap::new();
    let mut chats = (Vec::new(), Vec::new(), Vec::new()); // replaced, added, removed
    let data_in_backup = folder.join(backup::DATA_FOLDER);
    let chat_id = |rel: &str| -> Option<String> {
        let id = rel.strip_prefix("chats/")?.strip_suffix(".json")?;
        observatory_chats::is_valid_chat_id(id).then(|| id.to_owned())
    };
    for f in &checked.manifest.files {
        let Ok(store) = layout::check_rel_path(&f.path) else {
            continue;
        };
        let row = rows.entry(store.name()).or_default();
        row.backup += 1;
        match here_map.get(f.path.as_str()) {
            None => {
                row.added += 1;
                if let Some(id) = chat_id(&f.path) {
                    chats.1.push(json!({ "id": id, "title": chat_title(&join_rel(&data_in_backup, &f.path)) }));
                }
            }
            Some(h) => {
                let same = h.bytes == f.bytes
                    && backup::hash_file(&join_rel(&paths.data, &f.path))
                        .is_ok_and(|(_, s)| s == f.sha256);
                if same {
                    row.same += 1;
                } else {
                    row.replaced += 1;
                    if let Some(id) = chat_id(&f.path) {
                        chats.0.push(json!({ "id": id, "title": chat_title(&join_rel(&paths.data, &f.path)) }));
                    }
                }
            }
        }
    }
    for f in &here.files {
        let row = rows.entry(f.store.name()).or_default();
        row.here += 1;
        if !backup_map.contains_key(f.rel.as_str()) {
            row.removed += 1;
            if let Some(id) = chat_id(&f.rel) {
                chats
                    .2
                    .push(json!({ "id": id, "title": chat_title(&join_rel(&paths.data, &f.rel)) }));
            }
        }
    }
    let list = |mut v: Vec<Value>| {
        let total = v.len();
        v.truncate(LIST_LIMIT);
        json!({ "total": total, "items": v })
    };
    let m = &checked.manifest;
    let report = json!({
        "folder": folder.display().to_string(),
        "name": folder.file_name().map(|n| n.to_string_lossy().into_owned()),
        "createdAt": m.created_at,
        "appVersion": m.app_version,
        "kind": m.kind,
        "counts": m.counts,
        "stores": rows.iter().map(|(store, r)| json!({
            "store": store, "backup": r.backup, "here": r.here, "same": r.same,
            "replaced": r.replaced, "added": r.added, "removed": r.removed,
        })).collect::<Vec<_>>(),
        "chats": { "replaced": list(chats.0), "added": list(chats.1), "removed": list(chats.2) },
        "excludedHere": here.excluded,
        "manifestSha256": checked.manifest_sha256,
    });
    Ok((checked, report))
}

/// The owner is told this when the backup changed between the check and staging.
pub const CHANGED_SINCE_CHECK: &str = "This backup changed after it was checked, so it was not prepared. Choose Restore from backup… again to check it as it is now.";

/// Copies a checked backup into `restore/staged/`, verifies the copy and records the restore
/// as pending for the next start. The data in use is not touched. `seen` is the
/// `manifestSha256` of the check the owner saw: the backup and the staged copy must both still
/// have that manifest.
pub fn stage(paths: &AppPaths, checked: &Checked, seen: &str) -> Result<Value, String> {
    if journal_file(paths).exists() {
        return Err("A restore is being applied. Restart Observatory first.".to_owned());
    }
    if checked.manifest_sha256 != seen {
        return Err(CHANGED_SINCE_CHECK.to_owned());
    }
    let need: u64 = checked.manifest.files.iter().map(|f| f.bytes).sum();
    let current: u64 = layout::collect(&paths.data)
        .map(|c| c.files.iter().map(|f| f.bytes).sum())
        .unwrap_or(0);
    // The staged copy, plus the automatic backup of the current data taken at the next start.
    let total = need + current + backup::SPACE_MARGIN;
    if let Some(free) = crate::win_fs::free_space(&paths.data)
        && free < total
    {
        return Err(format!(
            "There is not enough free space to restore this backup: it needs about {} (the backup, plus a backup of your current data) and {} is free.",
            backup::human_bytes(total),
            backup::human_bytes(free)
        ));
    }
    clear_staging(paths)?;
    let staged = staged_dir(paths);
    let result = (|| -> Result<(), String> {
        fs::create_dir_all(staged.join(backup::DATA_FOLDER)).map_err(|e| e.to_string())?;
        for f in &checked.manifest.files {
            let from = join_rel(&checked.dir.join(backup::DATA_FOLDER), &f.path);
            let to = join_rel(&staged.join(backup::DATA_FOLDER), &f.path);
            backup::copy_hashed(&from, &to).map_err(|e| format!("{}: {e}", f.path))?;
        }
        backup::copy_hashed(
            &checked.dir.join(backup::MANIFEST_FILE),
            &staged.join(backup::MANIFEST_FILE),
        )
        .map_err(|e| e.to_string())?;
        if backup::check(&staged, &options())?.manifest_sha256 != seen {
            return Err(CHANGED_SINCE_CHECK.to_owned());
        }
        let pending = json!({
            "source": checked.dir.display().to_string(),
            "createdAt": checked.manifest.created_at,
            "stagedAt": now_iso(),
            "files": checked.manifest.files.len(),
            "bytes": need,
            "manifestSha256": seen,
        });
        write_atomic(&pending_file(paths), pending.to_string().as_bytes())
            .map_err(|e| e.to_string())
    })();
    if let Err(e) = result {
        let _ = clear_staging(paths);
        return Err(format!(
            "The backup could not be prepared for restoring: {e} Nothing was changed."
        ));
    }
    Ok(pending(paths).unwrap_or(Value::Null))
}

/// The restore waiting for the next start, if any.
pub fn pending(paths: &AppPaths) -> Option<Value> {
    let bytes = fs::read(pending_file(paths)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Drops a staged restore. `false` when there was none.
pub fn cancel(paths: &AppPaths) -> Result<bool, String> {
    if journal_file(paths).exists() {
        return Err("A restore is being applied. Restart Observatory first.".to_owned());
    }
    let had = pending_file(paths).exists() || staged_dir(paths).exists();
    clear_staging(paths)?;
    Ok(had)
}

fn clear_staging(paths: &AppPaths) -> Result<(), String> {
    let _ = fs::remove_file(pending_file(paths));
    let staged = staged_dir(paths);
    match fs::symlink_metadata(&staged) {
        Ok(m) if is_link(&m) => fs::remove_dir(&staged)
            .or_else(|_| fs::remove_file(&staged))
            .map_err(|e| e.to_string()),
        Ok(_) => fs::remove_dir_all(&staged)
            .map_err(|e| format!("Could not clear {} ({e}).", staged.display())),
        Err(_) => Ok(()),
    }
}

/// Where [`apply_with`] is about to act; tests stop or fail it there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    MoveAside(String),
    Place(String),
    Verified,
}

/// What a test hook does at a step.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the tests simulate a crash")
)]
pub enum Stop {
    /// The step fails: the rollback runs at once.
    Fail(String),
    /// The process "dies": nothing more happens (the journal stays for the next start).
    Crash,
}

type Hook<'a> = &'a dyn Fn(&Step) -> Result<(), Stop>;

/// Applies a pending restore at start-up, or finishes the rollback of one that was cut off.
pub fn apply_at_start(paths: &AppPaths) -> Vec<Notice> {
    apply_with(paths, &|_| Ok(()))
}

fn notice(title: &str, detail: String) -> Notice {
    Notice {
        title: title.to_owned(),
        detail,
    }
}

fn remove_entry(path: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() && !is_link(&m) => fs::remove_dir_all(path),
        Ok(m) if m.is_dir() => fs::remove_dir(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Top-level state entries in the data folder now.
fn state_entries(data: &Path) -> BTreeSet<String> {
    fs::read_dir(data)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| is_state_top(n))
                .collect()
        })
        .unwrap_or_default()
}

/// Puts the data back as the journal says it was. Idempotent: safe to run again after a crash.
fn rollback(paths: &AppPaths) -> Result<(), String> {
    let journal: Value = fs::read(journal_file(paths))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or("the restore journal can't be read")?;
    let existed: BTreeSet<String> = journal["existed"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let aside = rollback_dir(paths);
    for name in state_entries(&paths.data) {
        let moved_aside = fs::symlink_metadata(aside.join(&name)).is_ok();
        if moved_aside || !existed.contains(&name) {
            remove_entry(&paths.data.join(&name)).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    if let Ok(entries) = fs::read_dir(&aside) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_state_top(&name) {
                continue;
            }
            let target = paths.data.join(&name);
            if fs::symlink_metadata(&target).is_err() {
                fs::rename(entry.path(), &target).map_err(|e| format!("{name}: {e}"))?;
            }
        }
    }
    let _ = fs::remove_dir_all(&aside);
    fs::remove_file(journal_file(paths)).map_err(|e| e.to_string())
}

/// [`apply_at_start`] with a hook before each step (tests).
pub fn apply_with(paths: &AppPaths, hook: Hook<'_>) -> Vec<Notice> {
    if journal_file(paths).exists() {
        let result = rollback(paths);
        let _ = clear_staging(paths);
        return vec![match result {
            Ok(()) => notice(
                "A restore was interrupted",
                "Observatory put your data back exactly as it was before the restore. Nothing was lost; you can try the restore again.".to_owned(),
            ),
            Err(e) => notice(
                "An interrupted restore could not be undone",
                format!("{e}. The data from before the restore is in the restore\\rollback folder and in the backups folder."),
            ),
        }];
    }
    if !pending_file(paths).exists() {
        return Vec::new();
    }
    let staged = staged_dir(paths);
    let seen = pending(paths).and_then(|p| p["manifestSha256"].as_str().map(str::to_owned));
    let checked = match backup::check(&staged, &options()).and_then(|c| {
        if seen.as_deref() == Some(c.manifest_sha256.as_str()) {
            Ok(c)
        } else {
            Err("it is not the backup that was checked".to_owned())
        }
    }) {
        Ok(c) => c,
        Err(e) => {
            let _ = clear_staging(paths);
            return vec![notice(
                "The restore was not applied",
                format!(
                    "The copy prepared for it no longer checks out ({e}). Nothing was changed."
                ),
            )];
        }
    };
    let stores = manifest::current(paths);
    let pre = match backup::write(
        &paths.data,
        &paths.backups,
        &format!("{PRE_RESTORE_PREFIX}-{}", backup::stamp_now()),
        PRE_RESTORE_PREFIX,
        &stores,
        &NoLocks,
    ) {
        Ok(w) => w,
        Err(e) => {
            let _ = clear_staging(paths);
            return vec![notice(
                "The restore was not applied",
                format!(
                    "Observatory backs up your current data first, and that failed: {e} Nothing was changed."
                ),
            )];
        }
    };
    let existed = state_entries(&paths.data);
    let journal = json!({ "phase": "applying", "existed": existed, "preRestore": pre.folder, "at": now_iso() });
    if let Err(e) = write_atomic(&journal_file(paths), journal.to_string().as_bytes()) {
        let _ = clear_staging(paths);
        return vec![notice(
            "The restore was not applied",
            format!("{e}. Nothing was changed."),
        )];
    }
    let aside = rollback_dir(paths);
    let result = (|| -> Result<(), Stop> {
        let fail = |e: String| Stop::Fail(e);
        fs::create_dir_all(&aside).map_err(|e| fail(e.to_string()))?;
        for name in &existed {
            hook(&Step::MoveAside(name.clone()))?;
            fs::rename(paths.data.join(name), aside.join(name))
                .map_err(|e| fail(format!("{name}: {e}")))?;
        }
        let from = staged.join(backup::DATA_FOLDER);
        let mut names: Vec<String> = fs::read_dir(&from)
            .map(|es| {
                es.flatten()
                    .filter_map(|e| e.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        for name in names.iter().filter(|n| is_state_top(n)) {
            hook(&Step::Place(name.clone()))?;
            fs::rename(from.join(name), paths.data.join(name))
                .map_err(|e| fail(format!("{name}: {e}")))?;
        }
        for f in &checked.manifest.files {
            let (bytes, sha) = backup::hash_file(&join_rel(&paths.data, &f.path))
                .map_err(|e| fail(format!("{}: {e}", f.path)))?;
            if bytes != f.bytes || sha != f.sha256 {
                return Err(fail(format!("{} did not arrive intact", f.path)));
            }
        }
        hook(&Step::Verified)
    })();
    match result {
        Ok(()) => {
            let _ = fs::remove_file(journal_file(paths));
            let _ = fs::remove_dir_all(&aside);
            let _ = clear_staging(paths);
            backup::prune(&paths.backups, PRE_RESTORE_PREFIX, KEEP_PRE_RESTORE);
            vec![notice(
                "Restored from your backup",
                format!(
                    "Observatory now has the data from the backup made {}. Your data from before the restore was backed up to {}.",
                    checked.manifest.created_at, pre.name
                ),
            )]
        }
        Err(Stop::Crash) => Vec::new(),
        Err(Stop::Fail(e)) => {
            let back = rollback(paths);
            let _ = clear_staging(paths);
            vec![match back {
                Ok(()) => notice(
                    "The restore could not be finished",
                    format!(
                        "{e}. Your data was put back exactly as it was before; nothing was lost."
                    ),
                ),
                Err(b) => notice(
                    "The restore failed and could not be undone",
                    format!(
                        "{e}; putting the data back also failed ({b}). Your data from before the restore is in {}.",
                        pre.folder
                    ),
                ),
            }]
        }
    }
}

#[cfg(test)]
#[path = "restore_tests.rs"]
mod tests;
