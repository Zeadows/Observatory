//! `<data>/knowledge/<collection id>/`: `collection.json` (name, sources, one row per file) and
//! one passage file per indexed document.
//!
//! Every write is atomic, and a passage file is written under a new name before the row that
//! names it, so whatever interrupts a change leaves the last good state. A passage file never
//! changes after it is written. A file that can't be read is renamed to `*.damaged-<time>.json`
//! and reported. It is never written over. A file from a newer version is left as it is.

use super::passages::Passage;
use crate::dev::checkpoints::check_store_dir;
use observatory_chats::{base64, is_valid_chat_id, new_chat_id, now_iso, write_atomic};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const COLLECTION_FORMAT: &str = "observatory-knowledge-collection";
const PASSAGES_FORMAT: &str = "observatory-knowledge-passages";
pub const VERSION: u64 = 1;
pub const COLLECTION_FILE: &str = "collection.json";
/// In the name of a file that could not be read and was moved aside.
pub(crate) const DAMAGED: &str = ".damaged-";
const DELETING: &str = "deleting-";
/// The biggest file read back (a big document with vectors is some tens of MiB).
pub const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_NAME_CHARS: usize = 80;
/// Passages kept in memory between questions; more than this starts afresh.
const CACHED_PASSAGES: usize = 60_000;
/// How many skipped items a source lists by name (the rest are counted).
pub const SKIPPED_LISTED: usize = 200;

pub const GONE: &str = "That collection doesn’t exist any more.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Collection {
    format: String,
    version: u64,
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub sources: Vec<Source>,
    #[serde(default)]
    pub files: Vec<FileRow>,
}

impl Collection {
    pub fn passages(&self) -> usize {
        self.files.iter().map(|f| f.passages).sum()
    }

    pub fn source(&self, id: &str) -> Option<&Source> {
        self.sources.iter().find(|s| s.id == id)
    }

    /// The full path of a file row, when its source still exists.
    pub fn path_of(&self, file: &FileRow) -> Option<PathBuf> {
        let source = self.source(&file.source)?;
        Some(match source.kind {
            SourceKind::File => PathBuf::from(&source.path),
            SourceKind::Folder => file
                .label
                .split('/')
                .fold(PathBuf::from(&source.path), |p, part| p.join(part)),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SourceKind {
    File,
    Folder,
}

/// A file or folder I added.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub id: String,
    pub kind: SourceKind,
    pub path: String,
    pub added_at: String,
    /// Items inside a folder that the rules left out, and why (the first [`SKIPPED_LISTED`]).
    #[serde(default)]
    pub skipped: Vec<Skipped>,
    #[serde(default)]
    pub skipped_total: usize,
    /// Every file that was opened and is not a document, so it is not "new" at each check.
    #[serde(default)]
    pub left_out: Vec<LeftOut>,
    /// Why only part of the folder was looked at, when that is so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial: Option<String>,
    /// Why the source itself could not be used the last time (gone, or not allowed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

impl Source {
    /// What the page lists as skipped, and how many there are in all.
    pub fn all_skipped(&self) -> (Vec<Skipped>, usize) {
        let shown = self
            .skipped
            .iter()
            .cloned()
            .chain(self.left_out.iter().map(|f| Skipped {
                path: f.path.clone(),
                reason: f.reason.clone(),
            }))
            .take(SKIPPED_LISTED)
            .collect();
        (shown, self.skipped_total + self.left_out.len())
    }
}

/// A file inside a folder that was looked into and is not a document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    pub path: String,
    pub reason: String,
    pub bytes: u64,
    pub modified: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileState {
    Indexed,
    /// Read, but there is no text in it (a scanned PDF, an empty file).
    NoText,
    Failed,
}

/// One document of a collection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRow {
    pub id: String,
    pub source: String,
    /// The path inside its folder (`/`-separated), or the file's name.
    pub label: String,
    pub state: FileState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub bytes: u64,
    /// The file's last change, in nanoseconds since 1970 (0: unknown).
    pub modified: u64,
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub passages: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<u32>,
    /// Only the start of a very long document was indexed.
    #[serde(default)]
    pub truncated: bool,
    /// The embedding model its vectors come from; none when only keywords can find it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub indexed_at: String,
    /// The passage file (`<data>.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct StoredPassages {
    format: String,
    version: u64,
    model: Option<String>,
    dims: usize,
    passages: Vec<Passage>,
    /// Every vector after the other, as little-endian 32-bit floats in base64.
    vectors: Option<String>,
}

/// A passage file in memory.
#[derive(Debug)]
pub struct Document {
    pub model: Option<String>,
    pub passages: Vec<Passage>,
    /// Each passage's heading and text in lower case, for keyword search.
    pub lower: Vec<String>,
    dims: usize,
    vectors: Vec<f32>,
}

impl Document {
    pub fn vector(&self, i: usize) -> Option<&[f32]> {
        if self.dims == 0 {
            return None;
        }
        self.vectors.get(i * self.dims..(i + 1) * self.dims)
    }
}

/// Why a document's passages can't be used. `lost`: they are gone for good (indexing again
/// makes new ones), rather than only out of reach just now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unread {
    pub reason: String,
    pub lost: bool,
}

/// A folder in the store, as the page lists it.
#[derive(Debug)]
pub enum Entry {
    Good(Collection),
    /// Made by a newer version: shown, never changed.
    Newer {
        id: String,
        name: String,
    },
    /// Its `collection.json` can't be read. It was moved aside, and nothing replaced it.
    Damaged {
        id: String,
        reason: String,
    },
}

pub struct KnowledgeStore {
    dir: PathBuf,
    io: Mutex<()>,
    cache: Mutex<HashMap<String, Arc<Document>>>,
    /// Passage files written but not yet named by a row (an indexing job saves its rows in
    /// batches), so cleaning up keeps them.
    pending: Mutex<HashSet<String>>,
}

/// Why a file of a store could not be used (project memory reads its files the same way).
pub(crate) enum Problem {
    Missing,
    /// It could not be read just now (locked, no permission): nothing is moved.
    Io(io::Error),
    Newer(Value),
    Damaged,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reads one JSON file of ours, checking its format name and that its version is at most
/// `newest`, which each store counts for itself.
pub(crate) fn read_json<T: serde::de::DeserializeOwned>(
    path: &Path,
    format: &str,
    newest: u64,
) -> Result<T, Problem> {
    let meta = fs::symlink_metadata(path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            Problem::Missing
        } else {
            Problem::Io(e)
        }
    })?;
    if !meta.is_file() || crate::win_fs::is_link(&meta) || meta.len() > MAX_FILE_BYTES {
        return Err(Problem::Io(io::Error::other("it is not a plain file")));
    }
    let bytes = fs::read(path).map_err(Problem::Io)?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| Problem::Damaged)?;
    if value["format"] != format {
        return Err(Problem::Damaged);
    }
    match value["version"].as_u64() {
        Some(v) if v > newest => Err(Problem::Newer(value)),
        Some(_) => serde_json::from_value(value).map_err(|_| Problem::Damaged),
        None => Err(Problem::Damaged),
    }
}

/// Renames a file that can't be read, keeping its bytes.
pub(crate) fn set_aside(path: &Path) -> Result<(), String> {
    let stem = path
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let at = now_iso().replace([':', '.'], "-");
    let free = (0..100)
        .map(|n| {
            let more = if n == 0 {
                String::new()
            } else {
                format!("-{n}")
            };
            path.with_file_name(format!("{stem}{DAMAGED}{at}{more}.json"))
        })
        .find(|to| !to.exists());
    let renamed = match free {
        Some(to) => fs::rename(path, to).map_err(|e| e.to_string()),
        None => Err("no free name".to_owned()),
    };
    renamed.map_err(|e| format!("It could not be moved aside ({e}), so it was left as it is."))
}

/// Whether `name` is a file this store writes in a collection's folder.
pub fn is_store_file(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".json") else {
        return false;
    };
    let of_ours = |stem: &str| stem == "collection" || is_valid_chat_id(stem);
    of_ours(stem)
        || stem
            .split_once(DAMAGED)
            .is_some_and(|(of, at)| of_ours(of) && !at.is_empty())
}

pub fn check_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the collection a name.".to_owned());
    }
    if name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(format!(
            "A collection name is one line of at most {MAX_NAME_CHARS} characters."
        ));
    }
    Ok(name.to_owned())
}

const DAMAGED_REASON: &str = "Its list of files could not be read, so that list was moved aside and kept. Nothing replaced it, and your own files are not affected. Make a new collection from them, then delete this one.";

impl KnowledgeStore {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            io: Mutex::default(),
            cache: Mutex::default(),
            pending: Mutex::default(),
        }
    }

    fn folder(&self, id: &str) -> Result<PathBuf, String> {
        if is_valid_chat_id(id) {
            Ok(self.dir.join(id))
        } else {
            Err("Invalid collection id".to_owned())
        }
    }

    /// Runs `f` while nothing in the store changes (the backup copies files under it).
    pub fn with_lock<T>(&self, f: impl FnOnce() -> T) -> T {
        let _io = lock(&self.io);
        f()
    }

    fn check_dir(&self) -> Result<bool, String> {
        check_store_dir(&self.dir, "knowledge")
    }

    /// Every collection, by name.
    pub fn list(&self) -> Result<Vec<Entry>, String> {
        let _io = lock(&self.io);
        self.list_locked()
    }

    fn list_locked(&self) -> Result<Vec<Entry>, String> {
        if !self.check_dir()? {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let entries = fs::read_dir(&self.dir)
            .map_err(|e| format!("The knowledge folder could not be listed ({e})."))?;
        for entry in entries.flatten() {
            let Ok(id) = entry.file_name().into_string() else {
                continue;
            };
            let folder = fs::symlink_metadata(entry.path())
                .is_ok_and(|m| m.is_dir() && !crate::win_fs::is_link(&m));
            if !folder {
                continue;
            }
            if id.strip_prefix(DELETING).is_some_and(is_valid_chat_id) {
                // A delete that was cut off.
                let _ = fs::remove_dir_all(entry.path());
            } else if is_valid_chat_id(&id)
                && let Some(found) = self.entry(&id)
            {
                out.push(found);
            }
        }
        out.sort_by_key(|e| match e {
            Entry::Good(c) => c.name.to_lowercase(),
            Entry::Newer { name, .. } => name.to_lowercase(),
            Entry::Damaged { .. } => String::new(),
        });
        Ok(out)
    }

    /// `None` for no folder, or an empty one (a create that was cut off before its first write).
    fn entry(&self, id: &str) -> Option<Entry> {
        let folder = self.dir.join(id);
        let damaged = |reason: String| {
            Some(Entry::Damaged {
                id: id.to_owned(),
                reason,
            })
        };
        let read: Result<Collection, Problem> =
            read_json(&folder.join(COLLECTION_FILE), COLLECTION_FORMAT, VERSION);
        match read {
            Ok(mut c) => {
                id.clone_into(&mut c.id);
                Some(Entry::Good(c))
            }
            Err(Problem::Newer(v)) => Some(Entry::Newer {
                id: id.to_owned(),
                name: v["name"].as_str().unwrap_or("A collection").to_owned(),
            }),
            Err(Problem::Damaged) => damaged(match set_aside(&folder.join(COLLECTION_FILE)) {
                Ok(()) => DAMAGED_REASON.to_owned(),
                Err(e) => format!("Its list of files could not be read. {e}"),
            }),
            Err(Problem::Io(e)) => damaged(format!(
                "Its list of files could not be opened ({e}). It was left as it is. Try again later."
            )),
            Err(Problem::Missing) => {
                let empty = fs::read_dir(&folder).map_or(true, |mut d| d.next().is_none());
                if empty {
                    None
                } else {
                    damaged(DAMAGED_REASON.to_owned())
                }
            }
        }
    }

    fn open(&self, id: &str) -> Result<Collection, String> {
        self.folder(id)?;
        if !self.check_dir()? {
            return Err(GONE.to_owned());
        }
        match self.entry(id) {
            Some(Entry::Good(c)) => Ok(c),
            Some(Entry::Newer { name, .. }) => Err(format!(
                "“{name}” was made by a newer version of Observatory, so it can’t be used or changed here."
            )),
            Some(Entry::Damaged { reason, .. }) => {
                Err(format!("This collection can’t be read. {reason}"))
            }
            None => Err(GONE.to_owned()),
        }
    }

    pub fn get(&self, id: &str) -> Result<Collection, String> {
        let _io = lock(&self.io);
        self.open(id)
    }

    fn save(&self, c: &Collection) -> Result<(), String> {
        let path = self.dir.join(&c.id).join(COLLECTION_FILE);
        let bytes = serde_json::to_vec_pretty(c).map_err(|e| e.to_string())?;
        write_atomic(&path, &bytes).map_err(|e| format!("The collection could not be saved: {e}"))
    }

    fn name_is_free(&self, name: &str, but: Option<&str>) -> Result<(), String> {
        let taken = self.list_locked()?.iter().any(|e| {
            matches!(e, Entry::Good(c)
                if c.name.to_lowercase() == name.to_lowercase() && Some(c.id.as_str()) != but)
        });
        if taken {
            Err(format!("You already have a collection called “{name}”."))
        } else {
            Ok(())
        }
    }

    pub fn create(&self, name: &str) -> Result<Collection, String> {
        let name = check_name(name)?;
        let _io = lock(&self.io);
        self.name_is_free(&name, None)?;
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("The knowledge folder could not be made ({e})."))?;
        self.check_dir()?;
        let now = now_iso();
        let c = Collection {
            format: COLLECTION_FORMAT.to_owned(),
            version: VERSION,
            id: new_chat_id(),
            name,
            created_at: now.clone(),
            updated_at: now,
            sources: Vec::new(),
            files: Vec::new(),
        };
        fs::create_dir(self.dir.join(&c.id))
            .map_err(|e| format!("The collection could not be saved ({e})."))?;
        self.save(&c)?;
        Ok(c)
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<Collection, String> {
        let name = check_name(name)?;
        let _io = lock(&self.io);
        self.name_is_free(&name, Some(id))?;
        self.change(id, |c| {
            c.name = name;
            Ok(())
        })
    }

    /// Changes a collection as it is now on disk, then removes passage files nothing names.
    pub fn update(
        &self,
        id: &str,
        change: impl FnOnce(&mut Collection) -> Result<(), String>,
    ) -> Result<Collection, String> {
        let _io = lock(&self.io);
        self.change(id, change)
    }

    fn change(
        &self,
        id: &str,
        change: impl FnOnce(&mut Collection) -> Result<(), String>,
    ) -> Result<Collection, String> {
        let mut c = self.open(id)?;
        change(&mut c)?;
        c.updated_at = now_iso();
        self.save(&c)?;
        let named: HashSet<&str> = c.files.iter().filter_map(|f| f.data.as_deref()).collect();
        let mut pending = lock(&self.pending);
        pending.retain(|data| !named.contains(data.as_str()));
        for entry in fs::read_dir(self.dir.join(&c.id))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(data) = name.strip_suffix(".json")
                && is_valid_chat_id(data)
                && !named.contains(data)
                && !pending.contains(data)
            {
                let _ = fs::remove_file(entry.path());
                lock(&self.cache).remove(data);
            }
        }
        Ok(c)
    }

    /// Passage files a finished or stopped job never named go at the next change.
    pub fn forget_pending(&self) {
        lock(&self.pending).clear();
    }

    /// Deletes a collection, damaged ones too. The source files are never touched.
    pub fn delete(&self, id: &str) -> Result<(), String> {
        let folder = self.folder(id)?;
        let _io = lock(&self.io);
        if !self.check_dir()? {
            return Err(GONE.to_owned());
        }
        match fs::symlink_metadata(&folder) {
            Ok(m) if m.is_dir() && !crate::win_fs::is_link(&m) => {}
            Ok(_) => {
                return Err(
                    "That collection’s folder is a link, so it was left as it is.".to_owned(),
                );
            }
            Err(_) => return Err(GONE.to_owned()),
        }
        // Renamed first, so a delete that is cut off never looks like a damaged collection.
        let going = self.dir.join(format!("{DELETING}{id}"));
        let _ = fs::remove_dir_all(&going);
        lock(&self.cache).clear();
        fs::rename(&folder, &going)
            .and_then(|()| fs::remove_dir_all(&going))
            .map_err(|e| format!("The collection could not be deleted completely ({e})."))
    }

    /// Removes what interrupted saves left in the collections' folders. Returns how many files.
    pub fn sweep_temp_files(&self, older_than: std::time::Duration) -> usize {
        let _io = lock(&self.io);
        if !self.check_dir().unwrap_or(false) {
            return 0;
        }
        fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                is_valid_chat_id(&e.file_name().to_string_lossy())
                    && fs::symlink_metadata(e.path())
                        .is_ok_and(|m| m.is_dir() && !crate::win_fs::is_link(&m))
            })
            .map(|e| observatory_chats::sweep_temp_files(&e.path(), older_than).len())
            .sum()
    }

    /// Bytes on disk of one collection.
    pub fn size(&self, id: &str) -> u64 {
        self.folder(id)
            .ok()
            .and_then(|f| fs::read_dir(f).ok())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.metadata().ok())
            .filter(fs::Metadata::is_file)
            .map(|m| m.len())
            .sum()
    }

    /// Writes a new passage file and returns its name. It counts once [`Self::update`] names
    /// it in a row.
    pub fn write_passages(
        &self,
        id: &str,
        passages: &[Passage],
        vectors: Option<(&str, &[Vec<f32>])>,
    ) -> Result<String, String> {
        let folder = self.folder(id)?;
        let stored = StoredPassages {
            format: PASSAGES_FORMAT.to_owned(),
            version: VERSION,
            model: vectors.map(|(model, _)| model.to_owned()),
            dims: vectors.map_or(0, |(_, v)| v.first().map_or(0, Vec::len)),
            passages: passages.to_vec(),
            vectors: vectors.map(|(_, v)| {
                let bytes: Vec<u8> = v.iter().flatten().flat_map(|n| n.to_le_bytes()).collect();
                base64::encode(&bytes)
            }),
        };
        let bytes = serde_json::to_vec(&stored).map_err(|e| e.to_string())?;
        let data = new_chat_id();
        lock(&self.pending).insert(data.clone());
        write_atomic(&folder.join(format!("{data}.json")), &bytes)
            .map_err(|e| format!("Its passages could not be saved: {e}"))?;
        Ok(data)
    }

    /// A passage file. One that can't be read is moved aside, and the reason comes back.
    pub fn document(&self, id: &str, data: &str) -> Result<Arc<Document>, Unread> {
        let lost = |reason: &str| Unread {
            reason: reason.to_owned(),
            lost: true,
        };
        if let Some(found) = lock(&self.cache).get(data) {
            return Ok(Arc::clone(found));
        }
        if !is_valid_chat_id(data) {
            return Err(lost(
                "Its saved passages are not named properly. Index it again.",
            ));
        }
        let path = self
            .folder(id)
            .map_err(|e| lost(&e))?
            .join(format!("{data}.json"));
        let _io = lock(&self.io);
        let damaged = || match set_aside(&path) {
            Ok(()) => lost(
                "Its saved passages could not be read, so they were moved aside. Index it again.",
            ),
            Err(e) => lost(&format!("Its saved passages could not be read. {e}")),
        };
        let stored: StoredPassages =
            read_json(&path, PASSAGES_FORMAT, VERSION).map_err(|problem| match problem {
                Problem::Missing => lost("Its saved passages are missing. Index it again."),
                Problem::Newer(_) => Unread {
                    reason: "Its saved passages are from a newer version of Observatory."
                        .to_owned(),
                    lost: false,
                },
                Problem::Io(e) => Unread {
                    reason: format!("Its saved passages could not be opened ({e})."),
                    lost: false,
                },
                Problem::Damaged => damaged(),
            })?;
        let vectors: Vec<f32> = match stored.vectors.as_deref().map(base64::decode) {
            None => Vec::new(),
            Some(Some(bytes)) if bytes.len() == stored.dims * stored.passages.len() * 4 => bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect(),
            Some(_) => return Err(damaged()),
        };
        let document = Arc::new(Document {
            model: stored.model.filter(|_| !vectors.is_empty()),
            lower: stored
                .passages
                .iter()
                .map(|p| {
                    format!("{}\n{}", p.heading.as_deref().unwrap_or(""), p.text).to_lowercase()
                })
                .collect(),
            dims: if vectors.is_empty() { 0 } else { stored.dims },
            vectors,
            passages: stored.passages,
        });
        let mut cache = lock(&self.cache);
        let held: usize = cache.values().map(|d| d.passages.len()).sum();
        if held + document.passages.len() > CACHED_PASSAGES {
            cache.clear();
        }
        cache.insert(data.to_owned(), Arc::clone(&document));
        Ok(document)
    }
}
