//! Folder backups with a SHA-256 manifest (S3, owner decisions D9 and D2).
//!
//! A backup is a plain folder the owner can look into:
//!
//! ```text
//! Observatory-backup-20261209-143205/      (UTC time; -2, -3… if the name is taken)
//!   manifest.json                          what is inside, with a SHA-256 per file
//!   data/chats/<id>.json …                 the state files, laid out as in the data folder
//! ```
//!
//! `manifest.json` is `{ format: "observatory-backup", formatVersion: 1, app: "Observatory",
//! appVersion, createdAt, kind, stores: { chats: 1, … }, counts: { chats, uploads, skills,
//! trash, files, bytes }, files: [{ path, bytes, sha256 }], excluded: [name], skipped:
//! [{ path, reason }] }`. What is included is the allow-list in `layout.rs`: chats (and
//! damaged chat files), uploads (sent and unsent, and orphans), settings (and set-aside
//! copies), skills and their audit log, the trash and the data manifest. Logs, exports, the
//! lock file, temporary files and automatic backups are not; nor is anything this build does
//! not know, so a future credential store is left out by default.
//!
//! **Consistency.** Every save in Observatory replaces a whole file with a rename, so a file
//! copied at any moment is the old or the new version, never half of each. On top of that, each
//! file is copied while its store's lock is held ([`StoreLocks`]): a chat under that chat's
//! lock (a reply being saved waits, or finishes first), uploads under the upload lock, settings
//! under the settings lock, skills under the skills lock. Chats are copied before uploads:
//! sending marks the files sent before the message is saved, so every attachment a copied
//! chat names is already marked sent in the copied uploads. The trash is held for the whole
//! backup, so a chat can't move into or out of it meanwhile.
//!
//! **Verification.** The files are written into `<name>.partial`, then `manifest.json`, then
//! the whole folder is checked exactly as a restore checks it (every hash re-read from the
//! disk). Only then is it renamed to its final name, so a folder without `.partial` is always
//! complete. A failure removes the partial folder (it is the backup's own).

use crate::data::layout::{self, Found, Store, check_rel_path, join_rel};
use crate::win_fs::is_link;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub const FORMAT: &str = "observatory-backup";
pub const FORMAT_VERSION: u64 = 1;
pub const MANIFEST_FILE: &str = "manifest.json";
/// The folder inside a backup that holds the state files.
pub const DATA_FOLDER: &str = "data";
pub const PARTIAL_SUFFIX: &str = ".partial";
/// The name of a backup the owner asks for.
pub const MANUAL_PREFIX: &str = "Observatory-backup";
/// A manifest bigger than this is refused (it lists files; a real one is far smaller).
const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;
/// Room kept free on the destination beyond the backup itself.
pub const SPACE_MARGIN: u64 = 16 * 1024 * 1024;

/// One file in a backup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub chats: u64,
    pub uploads: u64,
    pub skills: u64,
    pub trash: u64,
    /// S16: knowledge collections (older backups don't have the number).
    #[serde(default)]
    pub knowledge: u64,
    /// S17: workflows (older backups don't have the number).
    #[serde(default)]
    pub workflows: u64,
    /// H7: scopes with notes, each project and "About me" (older backups don't have it).
    #[serde(default)]
    pub memory: u64,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

/// `manifest.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub format: String,
    pub format_version: u64,
    pub app: String,
    pub app_version: String,
    pub created_at: String,
    /// `manual`, `pre-migration`, `pre-restore` or `pre-import`.
    pub kind: String,
    /// The data manifest's store versions when the backup was made.
    #[serde(default)]
    pub stores: BTreeMap<String, u64>,
    #[serde(default)]
    pub counts: Counts,
    pub files: Vec<FileEntry>,
    #[serde(default)]
    pub excluded: Vec<String>,
    #[serde(default)]
    pub skipped: Vec<Skipped>,
}

/// How each file is copied consistently: `copy` runs while the lock of the store `rel` belongs
/// to is held.
pub trait StoreLocks: Send + Sync {
    fn hold(
        &self,
        store: Store,
        rel: &str,
        copy: &mut dyn FnMut() -> io::Result<FileEntry>,
    ) -> io::Result<FileEntry>;

    /// Runs `copy` while nothing in the knowledge collections changes. A collection's list
    /// names its passage files, so one collection is listed and copied as a whole.
    fn hold_collections(&self, copy: &mut dyn FnMut());
}

/// At start-up (before any service runs) nothing else writes, so no lock is needed.
pub struct NoLocks;

impl StoreLocks for NoLocks {
    fn hold(
        &self,
        _store: Store,
        _rel: &str,
        copy: &mut dyn FnMut() -> io::Result<FileEntry>,
    ) -> io::Result<FileEntry> {
        copy()
    }

    fn hold_collections(&self, copy: &mut dyn FnMut()) {
        copy();
    }
}

// ---- hashing -----------------------------------------------------------------------------------

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-256 of bytes in memory, lower-case hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The size and SHA-256 of a file, read in pieces.
pub fn hash_file(path: &Path) -> io::Result<(u64, String)> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((total, hex(&hasher.finalize())))
}

/// Copies `from` to a new file `to` (never over an existing one), hashing what is written, and
/// flushes it to the disk. `from` must be a plain file (links are never followed).
pub fn copy_hashed(from: &Path, to: &Path) -> io::Result<(u64, String)> {
    let meta = fs::symlink_metadata(from)?;
    if is_link(&meta) || !meta.is_file() {
        return Err(io::Error::other("it is a link or not a plain file"));
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut src = fs::File::open(from)?;
    let mut dst = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        dst.write_all(&buf[..n])?;
        total += n as u64;
    }
    dst.sync_all()?;
    Ok((total, hex(&hasher.finalize())))
}

/// Writes a new file and flushes it (for `manifest.json` and journals).
pub fn write_new_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// `20261209-143205` from the current UTC time.
pub fn stamp_now() -> String {
    stamp(&observatory_chats::now_iso())
}

/// `20261209-143205` from an ISO time `2026-12-09T14:32:05.123Z`.
pub fn stamp(iso: &str) -> String {
    let digits: String = iso.chars().take(19).filter(char::is_ascii_digit).collect();
    if digits.len() == 14 {
        format!("{}-{}", &digits[..8], &digits[8..])
    } else {
        "00000000-000000".to_owned()
    }
}

/// `<parent>/<name>`, or `<name>-2`, `-3`… when that (or its `.partial`) exists.
pub fn unused_folder(parent: &Path, name: &str) -> PathBuf {
    let mut n = 1u32;
    loop {
        let candidate = if n == 1 {
            name.to_owned()
        } else {
            format!("{name}-{n}")
        };
        let path = parent.join(&candidate);
        let partial = parent.join(format!("{candidate}{PARTIAL_SUFFIX}"));
        if fs::symlink_metadata(&path).is_err() && fs::symlink_metadata(&partial).is_err() {
            return path;
        }
        n += 1;
    }
}

/// What [`write`] made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Written {
    pub folder: String,
    pub name: String,
    pub counts: Counts,
    pub excluded: Vec<String>,
    pub skipped: Vec<Skipped>,
    /// Always true for a backup that was returned: it was re-read and every hash matched.
    pub verified: bool,
}

/// Plain-English text for an I/O error while backing up.
fn io_text(what: &str, path: &Path, e: &io::Error) -> String {
    if e.kind() == io::ErrorKind::StorageFull {
        format!(
            "The backup ran out of disk space while writing {}. Nothing was changed in Observatory.",
            path.display()
        )
    } else {
        format!("Could not {what} {} ({e}).", path.display())
    }
}

/// What a backup of `data` would hold: the files and their total size.
pub fn plan(data: &Path) -> Result<layout::Collected, String> {
    layout::collect(data)
        .map_err(|e| format!("Could not read the data folder {} ({e}).", data.display()))
}

/// Writes a backup of the state in `data` into a new folder `<parent>/<name>` and verifies it.
/// `kind` and `stores` go into the manifest; `locks` keeps each copy consistent.
pub fn write(
    data: &Path,
    parent: &Path,
    name: &str,
    kind: &str,
    stores: &BTreeMap<String, u64>,
    locks: &dyn StoreLocks,
) -> Result<Written, String> {
    let collected = plan(data)?;
    let need: u64 = collected.files.iter().map(|f| f.bytes).sum();
    fs::create_dir_all(parent).map_err(|e| io_text("create the folder", parent, &e))?;
    if let Some(free) = crate::win_fs::free_space(parent)
        && free < need + SPACE_MARGIN
    {
        return Err(format!(
            "There is not enough free space for this backup: it needs about {} and {} is free there.",
            human_bytes(need + SPACE_MARGIN),
            human_bytes(free)
        ));
    }
    let final_dir = unused_folder(parent, name);
    let final_name = final_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let partial = parent.join(format!("{final_name}{PARTIAL_SUFFIX}"));
    fs::create_dir(&partial).map_err(|e| io_text("create the backup folder", &partial, &e))?;
    match fill(data, &partial, kind, stores, collected, locks) {
        Ok(manifest) => {
            fs::rename(&partial, &final_dir).map_err(|e| {
                let _ = fs::remove_dir_all(&partial);
                io_text("finish the backup folder", &final_dir, &e)
            })?;
            Ok(Written {
                folder: final_dir.display().to_string(),
                name: final_name,
                counts: manifest.counts,
                excluded: manifest.excluded,
                skipped: manifest.skipped,
                verified: true,
            })
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&partial);
            Err(e)
        }
    }
}

fn fill(
    data: &Path,
    partial: &Path,
    kind: &str,
    stores: &BTreeMap<String, u64>,
    collected: layout::Collected,
    locks: &dyn StoreLocks,
) -> Result<Manifest, String> {
    let target = partial.join(DATA_FOLDER);
    let (knowledge, mut files): (Vec<Found>, Vec<Found>) = collected
        .files
        .into_iter()
        .partition(|f| f.store == Store::Knowledge);
    // Chats before uploads (see the module notes), then the rest.
    files.sort_by(|a, b| a.store.cmp(&b.store).then(a.rel.cmp(&b.rel)));
    let mut entries = Vec::with_capacity(files.len());
    let mut skipped: Vec<Skipped> = collected
        .skipped
        .into_iter()
        .map(|(path, reason)| Skipped { path, reason })
        .collect();
    let mut counts = Counts::default();
    let copy = |rel: &str| {
        copy_hashed(&join_rel(data, rel), &join_rel(&target, rel)).map(|(bytes, sha256)| {
            FileEntry {
                path: rel.to_owned(),
                bytes,
                sha256,
            }
        })
    };
    let mut copied: Vec<(Found, io::Result<FileEntry>)> = Vec::with_capacity(files.len());
    for f in files {
        let result = locks.hold(f.store, &f.rel, &mut || copy(&f.rel));
        copied.push((f, result));
    }
    let collections: BTreeSet<&str> = knowledge
        .iter()
        .filter_map(|f| f.rel.rsplit_once('/').map(|(folder, _)| folder))
        .collect();
    for folder in collections {
        let before = copied.len();
        // Listed again under the lock: indexing may have replaced files since the plan.
        locks.hold_collections(&mut || {
            for f in layout::collection_files(data, folder) {
                let result = copy(&f.rel);
                copied.push((f, result));
            }
        });
        if copied.len() == before {
            skipped.push(Skipped {
                path: folder.to_owned(),
                reason: "it was removed while the backup ran".to_owned(),
            });
        }
    }
    for (f, result) in copied {
        match result {
            Ok(entry) => {
                counts.files += 1;
                counts.bytes += entry.bytes;
                match f.store {
                    Store::Chats if f.rel.matches('/').count() == 1 => counts.chats += 1,
                    Store::Uploads
                        if f.rel.ends_with(".json") && f.rel.matches('/').count() == 1 =>
                    {
                        counts.uploads += 1;
                    }
                    Store::Skills if f.rel.ends_with("SKILL.md") => counts.skills += 1,
                    Store::Trash if f.rel.ends_with("/entry.json") => counts.trash += 1,
                    Store::Knowledge if f.rel.ends_with("/collection.json") => {
                        counts.knowledge += 1;
                    }
                    Store::Workflows if f.rel.ends_with("/workflow.json") => {
                        counts.workflows += 1;
                    }
                    Store::Memory if !f.rel.contains(crate::knowledge::store::DAMAGED) => {
                        counts.memory += 1;
                    }
                    _ => {}
                }
                entries.push(entry);
            }
            // Removed since it was listed (an unsent attachment cleaned up, say): not state.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let _ = fs::remove_file(join_rel(&target, &f.rel));
                skipped.push(Skipped {
                    path: f.rel.clone(),
                    reason: "it was removed while the backup ran".to_owned(),
                });
            }
            Err(e) => return Err(io_text("copy", &join_rel(data, &f.rel), &e)),
        }
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    let manifest = Manifest {
        format: FORMAT.to_owned(),
        format_version: FORMAT_VERSION,
        app: "Observatory".to_owned(),
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        created_at: observatory_chats::now_iso(),
        kind: kind.to_owned(),
        stores: stores.clone(),
        counts,
        files: entries,
        excluded: collected.excluded,
        skipped,
    };
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    let path = partial.join(MANIFEST_FILE);
    write_new_synced(&path, text.as_bytes()).map_err(|e| io_text("write", &path, &e))?;
    // Verify exactly as a restore would, re-reading every file from the disk.
    check(
        partial,
        &CheckOptions {
            allow_partial: true,
            known: stores.clone(),
        },
    )
    .map_err(|e| format!("The backup was written but did not verify: {e}"))?;
    Ok(manifest)
}

// ---- checking a backup (verification and the restore's dry run) ------------------------------

/// How [`check`] treats a folder.
#[derive(Clone, Debug, Default)]
pub struct CheckOptions {
    /// A `.partial` folder is accepted (the backup's own verification).
    pub allow_partial: bool,
    /// Store versions this build understands; a backup with newer ones is refused.
    pub known: BTreeMap<String, u64>,
}

/// A backup that passed every check.
#[derive(Clone, Debug)]
pub struct Checked {
    pub dir: PathBuf,
    pub manifest: Manifest,
    /// SHA-256 of the manifest.json bytes this check read. The manifest names every file with
    /// its own SHA-256, so this one value identifies the backup's whole content: a restore is
    /// staged only if it still matches the check the owner saw.
    pub manifest_sha256: String,
}

/// Size limits per file, as the stores apply them.
fn size_cap(store: Store, rel: &str) -> u64 {
    match store {
        Store::Chats | Store::Trash if rel.ends_with(".json") => {
            observatory_chats::MAX_CHAT_FILE_BYTES
        }
        Store::Uploads | Store::Trash => observatory_chats::MAX_UPLOAD_BYTES as u64 + 1024 * 1024,
        Store::Settings | Store::Manifest => 16 * 1024 * 1024,
        Store::Skills => 64 * 1024 * 1024,
        Store::Knowledge => crate::knowledge::store::MAX_FILE_BYTES,
        Store::Workflows => crate::workflows::store::MAX_FILE,
        Store::Memory => crate::memory::store::MAX_FILE_BYTES,
        Store::Chats => observatory_chats::MAX_CHAT_FILE_BYTES,
    }
}

/// Every plain file under `dir` (relative, `/`-separated). A link anywhere is an error.
fn files_on_disk(dir: &Path) -> Result<BTreeSet<String>, String> {
    let mut out = BTreeSet::new();
    let mut stack = vec![(dir.to_path_buf(), String::new(), 0usize)];
    while let Some((path, rel, depth)) = stack.pop() {
        let entries = fs::read_dir(&path)
            .map_err(|e| format!("its folder {} can't be read ({e})", path.display()))?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let child = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            let meta = fs::symlink_metadata(entry.path())
                .map_err(|e| format!("{child} can't be read ({e})"))?;
            if is_link(&meta) {
                return Err(format!(
                    "it contains a link or junction ({child}), and links are never followed"
                ));
            }
            if meta.is_dir() {
                if depth > 6 {
                    return Err(format!("{child} is nested too deeply"));
                }
                stack.push((entry.path(), child, depth + 1));
            } else {
                out.insert(child);
            }
        }
    }
    Ok(out)
}

/// Checks a backup folder completely: the manifest, every path against the allow-list, no
/// links, no files the manifest does not list, none missing, every size and every SHA-256.
/// The error names the problem in plain words.
pub fn check(dir: &Path, opts: &CheckOptions) -> Result<Checked, String> {
    let meta = fs::symlink_metadata(dir).map_err(|_| "That folder does not exist.".to_owned())?;
    if is_link(&meta) {
        return Err("That folder is a link, and links are never followed.".to_owned());
    }
    if !meta.is_dir() {
        return Err("That is a file, not a backup folder.".to_owned());
    }
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if name.ends_with(PARTIAL_SUFFIX) && !opts.allow_partial {
        return Err("This backup was never finished (its folder name ends in .partial), so it is incomplete and can't be restored.".to_owned());
    }
    let manifest_path = dir.join(MANIFEST_FILE);
    let mmeta = fs::symlink_metadata(&manifest_path).map_err(|_| {
        "This folder is not a complete Observatory backup: manifest.json is missing. The backup may have been interrupted, or this is a different folder.".to_owned()
    })?;
    if is_link(&mmeta) || !mmeta.is_file() {
        return Err("Its manifest.json is a link or not a file.".to_owned());
    }
    if mmeta.len() > MAX_MANIFEST_BYTES {
        return Err("Its manifest.json is too big to be a backup manifest.".to_owned());
    }
    let text =
        fs::read(&manifest_path).map_err(|e| format!("Its manifest.json can't be read ({e})."))?;
    let value: serde_json::Value = serde_json::from_slice(&text)
        .map_err(|_| "Its manifest.json is damaged (not valid JSON).".to_owned())?;
    if value.get("format").and_then(|v| v.as_str()) != Some(FORMAT) {
        return Err(
            "This is not an Observatory backup (its manifest says something else).".to_owned(),
        );
    }
    match value
        .get("formatVersion")
        .and_then(serde_json::Value::as_u64)
    {
        Some(v) if v > FORMAT_VERSION => {
            return Err(format!(
                "This backup was made by a newer version of Observatory (backup format {v}; this version reads format {FORMAT_VERSION}). Update Observatory to restore it."
            ));
        }
        Some(v) if v >= 1 => {}
        _ => return Err("Its manifest.json has no valid format version.".to_owned()),
    }
    let manifest: Manifest = serde_json::from_value(value)
        .map_err(|e| format!("Its manifest.json is damaged ({e})."))?;
    for (store, v) in &manifest.stores {
        if let Some(known) = opts.known.get(store)
            && v > known
        {
            return Err(format!(
                "This backup holds {store} saved by a newer version of Observatory (format {v}; this version understands {known}). Update Observatory to restore it."
            ));
        }
    }
    let mut listed = BTreeSet::new();
    let mut lower = BTreeSet::new();
    for f in &manifest.files {
        let store = check_rel_path(&f.path).map_err(|why| {
            format!(
                "Its manifest names a path that is not allowed ({}): {why}.",
                f.path
            )
        })?;
        if !lower.insert(f.path.to_lowercase()) {
            return Err(format!("Its manifest names {} twice.", f.path));
        }
        if f.sha256.len() != 64
            || !f
                .sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(format!(
                "Its manifest has no valid checksum for {}.",
                f.path
            ));
        }
        if f.bytes > size_cap(store, &f.path) {
            return Err(format!(
                "{} is bigger than Observatory allows for that kind of file.",
                f.path
            ));
        }
        listed.insert(f.path.clone());
    }
    let data = dir.join(DATA_FOLDER);
    let on_disk = match fs::symlink_metadata(&data) {
        Ok(m) if is_link(&m) => {
            return Err("Its data folder is a link, and links are never followed.".to_owned());
        }
        Ok(m) if m.is_dir() => {
            files_on_disk(&data).map_err(|e| format!("The backup is not safe to use: {e}."))?
        }
        Ok(_) => return Err("Its data folder is a file.".to_owned()),
        Err(_) if manifest.files.is_empty() => BTreeSet::new(),
        Err(_) => {
            return Err("This backup is incomplete: its data folder is missing.".to_owned());
        }
    };
    if let Some(extra) = on_disk.difference(&listed).next() {
        return Err(format!(
            "This backup contains a file its manifest does not list ({extra}). It may have been changed after it was made, so it is not used."
        ));
    }
    if let Some(missing) = listed.difference(&on_disk).next() {
        return Err(format!("This backup is incomplete: {missing} is missing."));
    }
    for f in &manifest.files {
        let path = join_rel(&data, &f.path);
        let (bytes, sha) =
            hash_file(&path).map_err(|e| format!("{} can't be read ({e}).", f.path))?;
        if bytes != f.bytes || sha != f.sha256 {
            return Err(format!(
                "{} does not match its checksum: the backup is damaged or was changed after it was made, so it is not used.",
                f.path
            ));
        }
        if let Some(id) = f
            .path
            .strip_prefix("chats/")
            .and_then(|n| n.strip_suffix(".json"))
            && observatory_chats::is_valid_chat_id(id)
        {
            let bytes = fs::read(&path).map_err(|e| format!("{} can't be read ({e}).", f.path))?;
            match observatory_chats::local_v1::decode_chat(&bytes) {
                Ok(chat) if chat.id() == id => {}
                Ok(_) => {
                    return Err(format!(
                        "{}: the id inside does not match the file name.",
                        f.path
                    ));
                }
                Err(reason) => {
                    return Err(format!("{} is not a readable chat ({reason}).", f.path));
                }
            }
        }
    }
    Ok(Checked {
        dir: dir.to_path_buf(),
        manifest,
        manifest_sha256: sha256_hex(&text),
    })
}

/// `1.2 GB`, `340 MB`, `12 KB`, `9 bytes`.
pub fn human_bytes(n: u64) -> String {
    const UNITS: [(&str, u64); 3] = [("GB", 1 << 30), ("MB", 1 << 20), ("KB", 1 << 10)];
    for (unit, size) in UNITS {
        if n >= size {
            return format!("{:.1} {unit}", n as f64 / size as f64);
        }
    }
    format!("{n} bytes")
}

/// Keeps the newest `keep` automatic backups named `<prefix>-…` in `dir` and removes older
/// ones, and any of that kind left `.partial`. Only folders this app names are touched, never
/// through a link.
pub fn prune(dir: &Path, prefix: &str, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut finished = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(&format!("{prefix}-")) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if is_link(&meta) || !meta.is_dir() {
            continue;
        }
        if name.ends_with(PARTIAL_SUFFIX) {
            let _ = fs::remove_dir_all(entry.path());
        } else {
            finished.push(name);
        }
    }
    finished.sort();
    let excess = finished.len().saturating_sub(keep);
    for name in &finished[..excess] {
        let _ = fs::remove_dir_all(dir.join(name));
    }
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
