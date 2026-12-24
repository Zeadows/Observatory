//! The data manifest and migrations (S3, review 02 R4).
//!
//! `<data>/observatory-data.json` records Observatory's own schema version for each store:
//!
//! ```text
//! { "format": "observatory-data", "stores": { "chats": 1, "settings": 1, "uploads": 1,
//!   "skills": 1, "trash": 1, "knowledge": 1, "memory": 1 }, "writtenBy": "0.0.1", "migrations": [ { store, from, to, at,
//!   snapshot } ] }
//! ```
//!
//! The files themselves stay LOCAL v1 (`version: 1`, the D12 compatibility layer in
//! `observatory-chats`): a store's number here tracks Observatory's own additions, which stay
//! additive keys. A migration may therefore never change a chat's, upload's or settings file's
//! own `version`; the runner refuses one that does.
//!
//! **Newer data.** When the manifest says a store is newer than this build knows, nothing is
//! migrated and the manifest is not rewritten. The per-file guard from S1a (`local_v1`) already
//! opens every newer chat, settings file and upload read-only; this only adds a notice.
//!
//! **Running migrations** (at start-up, under the data lock, before any service opens):
//! 1. an automatic backup of the whole state goes to `backups/pre-migration-<time>/`, and a
//!    marker (`observatory-data.migrating.json`) names it;
//! 2. each [`Migration`] (a pure function over one file's JSON or text) runs over its store's
//!    files; a file from a newer version is copied as it is;
//! 3. the manifest is written last and the marker removed.
//!
//! If a step fails, every store being migrated is put back from that backup, byte for byte,
//! and the app starts with a notice. If the app is cut off part way, the marker is still there
//! at the next start and the same is done before anything else.
//!
//! Today every store is at version 1 and [`MIGRATIONS`] is empty: the framework is tested with
//! migrations the tests supply.

use crate::data::backup::{self, CheckOptions, NoLocks};
use crate::data::layout::{self, join_rel};
use crate::paths::AppPaths;
use observatory_chats::{JsonValue, local_v1, now_iso, write_atomic};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const FORMAT: &str = "observatory-data";
/// Automatic backups before a migration are named `pre-migration-<time>`; the newest five are
/// kept.
pub const SNAPSHOT_PREFIX: &str = "pre-migration";
const KEEP_SNAPSHOTS: usize = 5;

/// The version every store started at (the first build with a data manifest). A store whose
/// version can't be read is taken to be at this version, so every migration since runs over it.
pub const OLDEST: u64 = 1;

/// The store versions this build reads and writes.
pub fn known() -> BTreeMap<String, u64> {
    [
        ("chats", 1),
        ("settings", 1),
        ("uploads", 1),
        ("skills", 1),
        ("trash", 1),
        ("knowledge", 1),
        ("workflows", 1),
        ("memory", 1),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

/// A pure change to one file of a store.
#[derive(Clone, Copy)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "no store has needed a migration yet; the tests build both kinds"
    )
)]
pub enum Transform {
    /// For JSON files (chats, upload descriptions, settings, trash entries).
    Json(fn(JsonValue) -> Result<JsonValue, String>),
    /// For text files (skills).
    Text(fn(String) -> Result<String, String>),
}

/// One step: `store` from version `from` to `to`.
///
/// A migration must be safe to run over a file that is already in the `to` shape: when the
/// manifest is missing or damaged and the data folder holds state, every store is taken to be
/// at [`OLDEST`] and every migration runs again (review S3: an older backup restored without a
/// manifest must still be migrated).
#[derive(Clone, Copy)]
pub struct Migration {
    pub store: &'static str,
    pub from: u64,
    pub to: u64,
    pub transform: Transform,
}

/// The migrations this build carries. None yet: every store is at version 1.
pub const MIGRATIONS: &[Migration] = &[];

/// Something start-up should tell the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub detail: String,
}

fn notice(title: impl Into<String>, detail: impl Into<String>) -> Notice {
    Notice {
        title: title.into(),
        detail: detail.into(),
    }
}

/// The marker written while a migration runs (beside the manifest).
pub fn marker_path(paths: &AppPaths) -> PathBuf {
    paths
        .manifest
        .with_file_name("observatory-data.migrating.json")
}

/// The manifest as read.
enum Read {
    Missing,
    Damaged(Vec<u8>),
    Found(Value),
}

fn read(path: &Path) -> Read {
    match fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Read::Missing,
        Err(_) => Read::Damaged(Vec::new()),
        Ok(bytes) => {
            match serde_json::from_slice::<Value>(local_v1::file_text(&bytes).as_bytes()) {
                Ok(v) if v.get("format").and_then(Value::as_str) == Some(FORMAT) => Read::Found(v),
                _ => Read::Damaged(bytes),
            }
        }
    }
}

/// The store versions a manifest records. A store it does not name counts as the version this
/// build knows (it did not exist when the manifest was written).
pub fn stores_of(value: &Value, known: &BTreeMap<String, u64>) -> BTreeMap<String, u64> {
    let mut out = known.clone();
    if let Some(o) = value.get("stores").and_then(Value::as_object) {
        for (k, v) in o {
            // A version that is not a whole number counts as newer than anything known.
            out.insert(k.clone(), v.as_u64().unwrap_or(u64::MAX));
        }
    }
    out
}

/// The store versions in the data folder's manifest now ([`inferred`] when it is missing or
/// can't be read).
pub fn current(paths: &AppPaths) -> BTreeMap<String, u64> {
    match read(&paths.manifest) {
        Read::Found(v) => stores_of(&v, &known()),
        _ => inferred(&paths.data, &known()),
    }
}

/// The store versions to assume when there is no readable manifest. A data folder with no
/// state yet (a first start) is at the `known` versions. One that holds any state never counts
/// as current: its stores are taken to be at [`OLDEST`], so a restored older backup, or data
/// from before the manifest existed, is still migrated. A folder that can't be listed counts as
/// holding state.
pub fn inferred(data: &Path, known: &BTreeMap<String, u64>) -> BTreeMap<String, u64> {
    let has_state = layout::collect(data).map_or(true, |c| {
        c.files.iter().any(|f| f.store != layout::Store::Manifest)
    });
    if has_state {
        known.keys().map(|k| (k.clone(), OLDEST)).collect()
    } else {
        known.clone()
    }
}

fn write_manifest(
    path: &Path,
    mut value: Value,
    stores: &BTreeMap<String, u64>,
) -> Result<(), String> {
    if !value.is_object() {
        value = json!({});
    }
    value["format"] = json!(FORMAT);
    value["stores"] = json!(stores);
    value["writtenBy"] = json!(env!("CARGO_PKG_VERSION"));
    if value.get("migrations").and_then(Value::as_array).is_none() {
        value["migrations"] = json!([]);
    }
    let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    write_atomic(path, text.as_bytes()).map_err(|e| e.to_string())
}

/// The files a migration of `store` changes (relative paths). Chats and upload descriptions
/// kept in the trash are migrated with their store, so a chat restored from the trash later is
/// already in the current format.
fn store_files(data: &Path, store: &str) -> Result<Vec<String>, String> {
    let collected = layout::collect(data).map_err(|e| e.to_string())?;
    Ok(collected
        .files
        .into_iter()
        .map(|f| f.rel)
        .filter(|rel| {
            let parts: Vec<&str> = rel.split('/').collect();
            match (store, parts.as_slice()) {
                ("chats", ["chats", _] | ["trash", _, "chat.json"]) => true,
                ("uploads", ["uploads", name] | ["trash", _, "uploads", name]) => {
                    name.ends_with(".json")
                }
                ("settings", ["settings.json"]) => true,
                ("skills", ["skills", .., last]) => last.ends_with(".md"),
                ("trash", ["trash", _, "entry.json"]) => true,
                ("knowledge", ["knowledge", _, name])
                | ("workflows", ["workflows", .., name])
                | ("memory", ["memory", name]) => !name.contains(".damaged-"),
                _ => false,
            }
        })
        .collect())
}

/// Whether `store`'s files are LOCAL v1 files whose own `version` must never change.
fn is_local_v1(store: &str) -> bool {
    matches!(store, "chats" | "uploads" | "settings")
}

/// Applies one migration to one file's bytes. `Ok(None)`: leave the file as it is (it is from a
/// newer version, so the S1a guard keeps it read-only).
pub fn migrate_bytes(m: &Migration, bytes: &[u8]) -> Result<Option<Vec<u8>>, String> {
    match m.transform {
        Transform::Json(f) => {
            let value =
                local_v1::decode_json(bytes).map_err(|e| format!("not valid JSON ({e})"))?;
            let version = value.as_object().and_then(|o| o.get("version")).cloned();
            if is_local_v1(m.store)
                && let local_v1::VersionCheck::ReadOnly(_) =
                    local_v1::check_version(version.as_ref(), 1, "file")
            {
                return Ok(None);
            }
            let out = f(value)?;
            if is_local_v1(m.store)
                && out.as_object().and_then(|o| o.get("version")).cloned() != version
            {
                return Err("a migration may not change a LOCAL v1 file's own version".to_owned());
            }
            Ok(Some(local_v1::encode_json(&out).into_bytes()))
        }
        Transform::Text(f) => {
            let text =
                String::from_utf8(bytes.to_vec()).map_err(|_| "not UTF-8 text".to_owned())?;
            Ok(Some(f(text)?.into_bytes()))
        }
    }
}

/// The chain of migrations taking `store` from `from` to `to`, or `None` if there is none.
fn chain<'a>(
    table: &'a [Migration],
    store: &str,
    from: u64,
    to: u64,
) -> Option<Vec<&'a Migration>> {
    let mut out = Vec::new();
    let mut at = from;
    while at < to {
        let step = table
            .iter()
            .find(|m| m.store == store && m.from == at && m.to > at)?;
        out.push(step);
        at = step.to;
    }
    (at == to).then_some(out)
}

/// Puts every file of `stores` back as the snapshot has it, byte for byte: files the snapshot
/// lacks are removed, the rest are written from it and checked against its hashes.
pub fn restore_stores(data: &Path, snapshot: &Path, stores: &[String]) -> Result<(), String> {
    let checked = backup::check(snapshot, &CheckOptions::default())?;
    let in_snapshot: Vec<&backup::FileEntry> = checked
        .manifest
        .files
        .iter()
        .filter(|f| {
            layout::check_rel_path(&f.path).is_ok_and(|s| stores.contains(&s.name().to_owned()))
        })
        .collect();
    let now = layout::collect(data).map_err(|e| e.to_string())?;
    for f in now
        .files
        .iter()
        .filter(|f| stores.contains(&f.store.name().to_owned()))
    {
        if !in_snapshot.iter().any(|s| s.path == f.rel) {
            fs::remove_file(join_rel(data, &f.rel)).map_err(|e| format!("{}: {e}", f.rel))?;
        }
    }
    for f in in_snapshot {
        let from = join_rel(&snapshot.join(backup::DATA_FOLDER), &f.path);
        let to = join_rel(data, &f.path);
        let bytes = fs::read(&from).map_err(|e| format!("{}: {e}", f.path))?;
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", f.path))?;
        }
        write_atomic(&to, &bytes).map_err(|e| e.to_string())?;
        let (_, sha) = backup::hash_file(&to).map_err(|e| format!("{}: {e}", f.path))?;
        if sha != f.sha256 {
            return Err(format!("{} did not come back byte for byte", f.path));
        }
    }
    Ok(())
}

/// Brings the data folder up to the versions in `known` with `table` (the app passes
/// [`known()`] and [`MIGRATIONS`]). Run at start-up under the data lock, before any store opens.
/// Returns what the owner should be told (empty when all was routine).
pub fn prepare(
    paths: &AppPaths,
    known: &BTreeMap<String, u64>,
    table: &[Migration],
) -> Vec<Notice> {
    let mut notices = Vec::new();
    let marker = marker_path(paths);
    // A migration cut off part way: put its stores back first.
    if let Ok(bytes) = fs::read(&marker) {
        let m: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let snapshot = m["snapshot"].as_str().map(PathBuf::from);
        let stores: Vec<String> = m["stores"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        match snapshot.map(|s| restore_stores(&paths.data, &s, &stores)) {
            Some(Ok(())) => {
                let _ = fs::remove_file(&marker);
                notices.push(notice(
                    "An update of your data was interrupted",
                    "Observatory put your data back as it was before the update, from its automatic backup. Nothing was lost.",
                ));
            }
            other => {
                let why = match other {
                    Some(Err(e)) => e,
                    _ => "the marker names no backup".to_owned(),
                };
                notices.push(notice(
                    "An interrupted update of your data could not be undone",
                    format!("{why}. Your files were left as they are; the automatic backups are in the backups folder."),
                ));
                return notices;
            }
        }
    }
    let (value, stores) = match read(&paths.manifest) {
        // No manifest: a first start, or state from before the manifest existed (an older
        // backup restored, say). The versions are inferred, then migrated as usual.
        Read::Missing => (json!({}), inferred(&paths.data, known)),
        Read::Damaged(bytes) => {
            let aside = observatory_chats_unused(
                &paths.data,
                &format!("observatory-data.damaged-{}", backup::stamp_now()),
            );
            let _ = fs::write(&aside, &bytes);
            notices.push(notice(
                "The data manifest was damaged",
                format!(
                    "A copy was kept as {} and a new one written. Your data is treated as the oldest format and updated if needed; every file keeps its own version check, so nothing newer is ever changed.",
                    aside.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()
                ),
            ));
            (json!({}), inferred(&paths.data, known))
        }
        Read::Found(v) => {
            let s = stores_of(&v, known);
            (v, s)
        }
    };
    let newer: Vec<&String> = stores
        .iter()
        .filter(|(k, v)| known.get(*k).is_some_and(|kv| *v > kv))
        .map(|(k, _)| k)
        .collect();
    if !newer.is_empty() {
        notices.push(notice(
            "Some of your data is from a newer version of Observatory",
            format!(
                "The {} {} newer than this version understands. Files from a newer version open read-only and are never changed; nothing is converted. Update Observatory to use them fully.",
                newer.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
                if newer.len() == 1 { "store is" } else { "stores are" }
            ),
        ));
        return notices;
    }
    let mut plan: Vec<&Migration> = Vec::new();
    let mut migrating: Vec<String> = Vec::new();
    for (store, &want) in known {
        let have = stores.get(store).copied().unwrap_or(want);
        if have >= want {
            continue;
        }
        match chain(table, store, have, want) {
            Some(steps) => {
                plan.extend(steps);
                migrating.push(store.clone());
            }
            None => {
                notices.push(notice(
                    "Some of your data could not be updated",
                    format!("This version has no way to update {store} from format {have} to {want}. Nothing was changed."),
                ));
                return notices;
            }
        }
    }
    if plan.is_empty() {
        if value.get("writtenBy").and_then(Value::as_str) != Some(env!("CARGO_PKG_VERSION"))
            && let Err(e) = write_manifest(&paths.manifest, value, &stores)
        {
            notices.push(notice("The data manifest could not be written", e));
        }
        return notices;
    }
    let snapshot = match backup::write(
        &paths.data,
        &paths.backups,
        &format!("{SNAPSHOT_PREFIX}-{}", backup::stamp_now()),
        SNAPSHOT_PREFIX,
        &stores,
        &NoLocks,
    ) {
        Ok(w) => PathBuf::from(w.folder),
        Err(e) => {
            notices.push(notice(
                "Your data could not be updated",
                format!("Observatory backs up your data before updating it, and the backup failed: {e} Nothing was changed."),
            ));
            return notices;
        }
    };
    // The stores whose files may change: a chats or uploads migration also changes the trash.
    let mut touched = migrating.clone();
    let trash = layout::Store::Trash.name();
    if migrating.iter().any(|s| s == "chats" || s == "uploads")
        && !touched.iter().any(|s| s == trash)
    {
        touched.push(trash.to_owned());
    }
    let marker_body = json!({ "snapshot": snapshot.display().to_string(), "stores": touched });
    if let Err(e) = write_atomic(&marker, marker_body.to_string().as_bytes()) {
        notices.push(notice(
            "Your data could not be updated",
            format!("{e}. Nothing was changed."),
        ));
        return notices;
    }
    let mut done = stores.clone();
    let mut log = value
        .get("migrations")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let result = (|| -> Result<(), String> {
        for m in &plan {
            for rel in store_files(&paths.data, m.store)? {
                let path = join_rel(&paths.data, &rel);
                let bytes = fs::read(&path).map_err(|e| format!("{rel}: {e}"))?;
                if let Some(out) = migrate_bytes(m, &bytes).map_err(|e| format!("{rel}: {e}"))?
                    && out != bytes
                {
                    write_atomic(&path, &out).map_err(|e| format!("{rel}: {e}"))?;
                }
            }
            done.insert(m.store.to_owned(), m.to);
            log.push(
                json!({ "store": m.store, "from": m.from, "to": m.to, "at": now_iso(),
                "snapshot": snapshot.file_name().map(|n| n.to_string_lossy().into_owned()) }),
            );
        }
        let mut v = value.clone();
        v["migrations"] = Value::Array(log.clone());
        write_manifest(&paths.manifest, v, &done)
    })();
    match result {
        Ok(()) => {
            let _ = fs::remove_file(&marker);
            backup::prune(&paths.backups, SNAPSHOT_PREFIX, KEEP_SNAPSHOTS);
            notices.push(notice(
                "Your data was updated for this version",
                format!(
                    "Updated: {}. A backup from before the update is in the backups folder ({}).",
                    migrating.join(", "),
                    snapshot
                        .file_name()
                        .map(|n| n.to_string_lossy())
                        .unwrap_or_default()
                ),
            ));
        }
        Err(e) => {
            let back = restore_stores(&paths.data, &snapshot, &touched);
            if back.is_ok() {
                let _ = fs::remove_file(&marker);
            }
            notices.push(notice(
                "Your data could not be updated",
                match back {
                    Ok(()) => format!("The update stopped ({e}), so everything was put back from the automatic backup, byte for byte. Nothing was lost."),
                    Err(b) => format!("The update stopped ({e}) and putting the data back also failed ({b}). Your automatic backup is in {}.", snapshot.display()),
                },
            ));
        }
    }
    notices
}

/// `<dir>/<stem>.json`, or `<stem>-2.json`… when taken.
fn observatory_chats_unused(dir: &Path, stem: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let name = if n == 1 {
            format!("{stem}.json")
        } else {
            format!("{stem}-{n}.json")
        };
        let p = dir.join(name);
        if fs::symlink_metadata(&p).is_err() {
            return p;
        }
        n += 1;
    }
}

#[cfg(test)]
#[path = "manifest_tests.rs"]
mod tests;
