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
//!    - the journal is rewritten with `phase: "committed"` (the commit point). Then files in
//!      the moved-aside folders that are not Observatory's data (not on the `layout`
//!      allow-list, so not in the pre-restore backup either) are moved to
//!      `restore/kept-<time>/`, the rollback copy is removed (or, if it can't be, set aside as
//!      below), then the staging, and the journal last.
//!
//!    If any step before the commit point fails, the rollback copy is put back. If the app is
//!    cut off before it, the journal (`applying`) is still there at the next start and the
//!    rollback runs first. Either way the data is exactly as it was before the restore, and the
//!    pre-restore backup exists as well. Cut off after the commit point, the next start sees
//!    `committed` and only finishes the tidying (the order above makes every crash point
//!    recognisable: a rollback copy is never left behind without a journal by this build).
//!
//! **A rollback folder with no journal** is never trusted: it can only be a leftover (an older
//! build, a failed delete), and rolling back "into" it would bring old data back over current
//! data. Before anything else, and before a new journal is written, it is moved to
//! `restore/rollback-leftover-<time>/`. It is never deleted and never reused.
//!
//! Logs, exports and the automatic backups are never touched by a restore.
//!
//! **Permissions (S2b).** `settings.json` carries permission settings (`mode`,
//! `allowedFolders`, `askBeforeLookup`, `permissionRules`). The check lists every difference
//! (`permissions` in the report, see `permissions::restore`). When the backup's are broader,
//! staging needs the native confirmation; without it `pending.json` records `keepPermissions`
//! and, after the placed files are checked and before the commit point, the permission
//! settings in use just before the restore are written back into the restored
//! `settings.json`, together with the record of changes from another computer (F4). A crash
//! before that write is committed rolls everything back; a failed write fails the restore.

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
/// `restore/kept-<time>`: files from the replaced folders that were not Observatory's data.
pub const KEPT_PREFIX: &str = "kept";
/// `restore/rollback-leftover-<time>`: a rollback folder found with no journal.
pub const LEFTOVER_PREFIX: &str = "rollback-leftover";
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

/// `restore/<stem>`, or `<stem>-2`… when taken.
fn unused_in_restore(paths: &AppPaths, stem: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let name = if n == 1 {
            stem.to_owned()
        } else {
            format!("{stem}-{n}")
        };
        let p = paths.restore.join(name);
        if fs::symlink_metadata(&p).is_err() {
            return p;
        }
        n += 1;
    }
}

/// Moves `restore/rollback` to `restore/rollback-leftover-<time>` (never deleting it). Returns
/// the new folder name.
fn set_aside_rollback(paths: &AppPaths) -> Result<String, String> {
    let to = unused_in_restore(paths, &format!("{LEFTOVER_PREFIX}-{}", backup::stamp_now()));
    fs::rename(rollback_dir(paths), &to).map_err(|e| {
        format!(
            "{} could not be moved aside ({e})",
            rollback_dir(paths).display()
        )
    })?;
    Ok(to
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default())
}

/// Files under the state folders in `root` that are not Observatory's data (not on the
/// `layout` allow-list: unknown files, temporary files, links), as `/`-separated relative
/// paths. Links are listed, never followed. A restore keeps these instead of removing them.
fn not_state_files(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let child = format!("{rel}/{}", entry.file_name().to_string_lossy());
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if meta.is_dir() && !is_link(&meta) {
                walk(&entry.path(), &child, out);
            } else if is_link(&meta) || layout::check_rel_path(&child).is_err() {
                out.push(child);
            }
        }
    }
    let mut out = Vec::new();
    for name in state_entries(root) {
        let path = root.join(&name);
        if fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir() && !is_link(&m)) {
            walk(&path, &name, &mut out);
        }
    }
    out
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
        // Files inside the folders a restore replaces that are not Observatory's data: moved
        // to restore\kept-<time> rather than removed.
        "keptAside": list(not_state_files(&paths.data).into_iter().map(Value::from).collect()),
        "manifestSha256": checked.manifest_sha256,
        // S2b: what the restore would change in what the model may do.
        "permissions": permission_diff(paths, &checked).to_json(),
    });
    Ok((checked, report))
}

/// The permission differences from the settings in use to the backup's (S2b).
pub fn permission_diff(paths: &AppPaths, checked: &Checked) -> crate::permissions::restore::Diff {
    use crate::permissions::restore::{diff, read_settings};
    let backup = read_settings(&join_rel(
        &checked.dir.join(backup::DATA_FOLDER),
        "settings.json",
    ));
    diff(&read_settings(&paths.settings), &backup)
}

/// The owner is told this when the backup changed between the check and staging.
pub const CHANGED_SINCE_CHECK: &str = "This backup changed after it was checked, so it was not prepared. Choose Restore from backup… again to check it as it is now.";

/// Copies a checked backup into `restore/staged/`, verifies the copy and records the restore
/// as pending for the next start. The data in use is not touched. `seen` is the
/// `manifestSha256` of the check the owner saw: the backup and the staged copy must both still
/// have that manifest.
/// Tests only: stages taking the backup's permission settings as they are.
#[cfg(test)]
pub fn stage(paths: &AppPaths, checked: &Checked, seen: &str) -> Result<Value, String> {
    stage_with(paths, checked, seen, false)
}

/// Stages the backup. `keep_permissions`: at the next start, put the permission settings in
/// use just before the restore back into the restored settings (the owner did not confirm the
/// backup's broader ones).
pub fn stage_with(
    paths: &AppPaths,
    checked: &Checked,
    seen: &str,
    keep_permissions: bool,
) -> Result<Value, String> {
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
        let mut pending = json!({
            "source": checked.dir.display().to_string(),
            "createdAt": checked.manifest.created_at,
            "stagedAt": now_iso(),
            "files": checked.manifest.files.len(),
            "bytes": need,
            "manifestSha256": seen,
        });
        if keep_permissions {
            pending["keepPermissions"] = json!(true);
        }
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
    /// About to write the safety state (kept permissions, the record of changes from another
    /// computer) into the restored `settings.json`, still before the commit point (F4).
    SafetyState,
    /// About to write the `committed` journal (the commit point).
    Commit,
    /// Committed; about to keep the files that are not data and remove the rollback copy.
    Committed,
    /// The rollback copy is gone; about to remove the staging and then the journal.
    RollbackRemoved,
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
    // Everything was moved back, so the rollback folder is empty now. It is removed only if
    // it is (never with its contents); otherwise it is set aside. The journal goes last, so a
    // crash before this point is recognised and the rollback simply runs again.
    if fs::symlink_metadata(&aside).is_ok() && fs::remove_dir(&aside).is_err() {
        set_aside_rollback(paths)?;
    }
    fs::remove_file(journal_file(paths)).map_err(|e| e.to_string())
}

fn read_journal(paths: &AppPaths) -> Option<Value> {
    serde_json::from_slice(&fs::read(journal_file(paths)).ok()?).ok()
}

/// After the commit point: keep the files that are not data, remove the rollback copy (or set
/// it aside), the staging, then the journal. Idempotent: the next start runs it again if it is
/// cut off. Returns how many files were kept, and where.
fn finish_commit(paths: &AppPaths, hook: Hook<'_>) -> Result<(usize, String), Stop> {
    let journal = read_journal(paths).unwrap_or(Value::Null);
    let kept_name = journal["kept"]
        .as_str()
        .filter(|n| n.starts_with(KEPT_PREFIX) && !n.contains(['/', '\\']) && !n.contains(".."))
        .unwrap_or(KEPT_PREFIX)
        .to_owned();
    hook(&Step::Committed)?;
    let aside = rollback_dir(paths);
    let kept = paths.restore.join(&kept_name);
    let keep_all = || -> Result<(), String> {
        for rel in not_state_files(&aside) {
            let to = join_rel(&kept, &rel);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("{rel}: {e}"))?;
            }
            fs::rename(join_rel(&aside, &rel), &to).map_err(|e| format!("{rel}: {e}"))?;
        }
        Ok(())
    };
    if fs::symlink_metadata(&aside).is_ok() {
        let kept_ok = keep_all();
        // Only once every file that is not data is safe elsewhere is the rollback copy (data
        // that is in the pre-restore backup) removed; otherwise the whole folder is set aside.
        if kept_ok.is_err() || fs::remove_dir_all(&aside).is_err() {
            set_aside_rollback(paths).map_err(Stop::Fail)?;
        }
    }
    let moved = count_files(&kept);
    hook(&Step::RollbackRemoved)?;
    let _ = clear_staging(paths);
    fs::remove_file(journal_file(paths)).map_err(|e| Stop::Fail(e.to_string()))?;
    Ok((moved, kept_name))
}

fn count_files(dir: &Path) -> usize {
    fs::read_dir(dir).map_or(0, |es| {
        es.flatten()
            .map(|e| match fs::symlink_metadata(e.path()) {
                Ok(m) if m.is_dir() && !is_link(&m) => count_files(&e.path()),
                _ => 1,
            })
            .sum()
    })
}

fn kept_text(kept: usize, name: &str) -> String {
    if kept == 0 {
        String::new()
    } else {
        format!(
            " {kept} other file{} in those folders, which Observatory does not use, {} kept in restore\\{name}.",
            if kept == 1 { "" } else { "s" },
            if kept == 1 { "was" } else { "were" }
        )
    }
}

/// [`apply_at_start`] with a hook before each step (tests).
pub fn apply_with(paths: &AppPaths, hook: Hook<'_>) -> Vec<Notice> {
    let committed = journal_file(paths).exists()
        && read_journal(paths).is_some_and(|j| j["phase"] == "committed");
    if committed {
        return match finish_commit(paths, hook) {
            Ok((kept, name)) => vec![notice(
                "A restore was finished",
                format!(
                    "Observatory was closed just after restoring your backup; it has now finished tidying up. Your data from before the restore is in the backups folder.{}",
                    kept_text(kept, &name)
                ),
            )],
            Err(Stop::Crash) => Vec::new(),
            Err(Stop::Fail(e)) => vec![notice(
                "A finished restore could not be tidied up",
                format!(
                    "{e}. Your restored data is in use; Observatory tries again at the next start."
                ),
            )],
        };
    }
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
    // A rollback folder without a journal is a leftover: never trusted, deleted or reused.
    let mut notices = Vec::new();
    if fs::symlink_metadata(rollback_dir(paths)).is_ok() {
        match set_aside_rollback(paths) {
            Ok(name) => notices.push(notice(
                "Files from an earlier restore were kept",
                format!("restore\\{name} in the data folder holds what an earlier restore left behind. Nothing in it was deleted or used; remove it when you are sure you don't need it."),
            )),
            Err(e) => {
                if pending_file(paths).exists() {
                    let _ = clear_staging(paths);
                    notices.push(notice(
                        "The restore was not applied",
                        format!("A folder left by an earlier restore is in the way: {e}. Nothing was changed."),
                    ));
                }
                return notices;
            }
        }
    }
    if !pending_file(paths).exists() {
        return notices;
    }
    notices.extend(apply_pending(paths, hook));
    notices
}

/// Applies the staged restore (there is one, and no journal or rollback folder).
fn apply_pending(paths: &AppPaths, hook: Hook<'_>) -> Vec<Notice> {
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
    // S2b: the permission settings in use now, to put back after the restore when the owner
    // did not confirm the backup's broader ones.
    let keep_permissions = pending(paths)
        .is_some_and(|p| p["keepPermissions"] == json!(true))
        .then(|| {
            crate::permissions::restore::keep(&crate::permissions::restore::read_settings(
                &paths.settings,
            ))
        });
    // H9: the record of changes from another computer (the change count, steps in progress,
    // the notes) is never rolled back by a restore: trust and approvals in the backup were
    // given before the changes since, so they ask again, and a step cut off by a crash is
    // still checked at launch.
    // D20: this PC's plug-ins stay as they are too: a backup never adds, changes or enables a
    // program.
    let own_settings = crate::permissions::restore::read_settings(&paths.settings);
    let remote_state = crate::permissions::mode::remote_state(&own_settings);
    let existed = state_entries(&paths.data);
    let aside = rollback_dir(paths);
    if fs::symlink_metadata(&aside).is_ok() {
        // Set aside above; one appearing since is not ours, and a rollback must never use it.
        let _ = clear_staging(paths);
        return vec![notice(
            "The restore was not applied",
            format!(
                "{} appeared while the restore was starting. Nothing was changed.",
                aside.display()
            ),
        )];
    }
    let kept_name = unused_in_restore(paths, &format!("{KEPT_PREFIX}-{}", backup::stamp_now()))
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let journal = json!({ "phase": "applying", "existed": existed, "preRestore": pre.folder, "kept": kept_name, "at": now_iso() });
    if let Err(e) = write_atomic(&journal_file(paths), journal.to_string().as_bytes()) {
        let _ = clear_staging(paths);
        return vec![notice(
            "The restore was not applied",
            format!("{e}. Nothing was changed."),
        )];
    }
    let result = (|| -> Result<(), Stop> {
        let fail = |e: String| Stop::Fail(e);
        // `create_dir`, not `create_dir_all`: it fails if the folder is somehow there.
        fs::create_dir(&aside).map_err(|e| fail(e.to_string()))?;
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
        hook(&Step::Verified)?;
        // F4: the safety state goes into the restored settings before the commit point, so
        // the backup's own grants are never in effect on their own: a crash before the commit
        // rolls everything back, and a failed write is a failed restore (rolled back too).
        hook(&Step::SafetyState)?;
        write_safety_state(
            paths,
            keep_permissions.as_ref(),
            &remote_state,
            &own_settings,
        )
        .map_err(fail)?;
        hook(&Step::Commit)?;
        let mut done = journal.clone();
        done["phase"] = json!("committed");
        write_atomic(&journal_file(paths), done.to_string().as_bytes()).map_err(|e| {
            fail(format!(
                "the restore could not be recorded as finished ({e})"
            ))
        })
    })();
    match result {
        Ok(()) => {
            backup::prune(&paths.backups, PRE_RESTORE_PREFIX, KEEP_PRE_RESTORE);
            let mut restored = format!(
                "Observatory now has the data from the backup made {}. Your data from before the restore was backed up to {}.",
                checked.manifest.created_at, pre.name
            );
            if keep_permissions.is_some() {
                restored.push_str(" Your permission settings (profile, folders, asking, saved permissions, Allow an unsigned Ollama) were kept as they were, as you chose.");
            }
            match finish_commit(paths, hook) {
                Ok((kept, name)) => vec![notice(
                    "Restored from your backup",
                    format!("{restored}{}", kept_text(kept, &name)),
                )],
                Err(Stop::Crash) => Vec::new(),
                Err(Stop::Fail(e)) => vec![notice(
                    "Restored from your backup",
                    format!(
                        "{restored} Tidying up afterwards did not finish ({e}); Observatory tries again at the next start."
                    ),
                )],
            }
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

/// F4 and H9: writes the safety state from before the restore into the restored
/// `settings.json`, in one write: the kept permission settings when the owner did not confirm
/// the backup's broader ones (S2b), and the record of changes from another computer, which a
/// restore never rolls back, and this PC's plug-ins (D20). Written only when the restored
/// settings would differ. An error stops the restore before its commit point.
fn write_safety_state(
    paths: &AppPaths,
    kept: Option<&Value>,
    before: &Value,
    own: &observatory_chats::Settings,
) -> Result<(), String> {
    use crate::permissions::mode::carry_remote_state as carry;
    let merge = |s: &mut observatory_chats::Settings| {
        if let Some(kept) = kept {
            crate::permissions::restore::put_back(s, kept);
        }
        carry(s, before);
        crate::mcp::config::carry(s, own);
    };
    let store = observatory_chats::SettingsStore::open(&paths.data).map_err(|e| e.to_string())?;
    let restored = store.get().map_err(|e| e.to_string())?;
    let mut merged = restored.clone();
    merge(&mut merged);
    if merged == restored {
        return Ok(());
    }
    store.update(merge).map(|_| ()).map_err(|e| {
        format!("the permission settings in use before the restore could not be kept ({e})")
    })
}

#[cfg(test)]
#[path = "restore_tests.rs"]
mod tests;
