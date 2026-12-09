//! The chat index (review stage S6a, report 04 F2/R2): what the chat list needs for each chat,
//! so listing chats no longer reads and parses every chat file.
//!
//! **Never the source of truth.** The chat files stay authoritative. The index is a cache kept
//! in memory and saved beside the data (`<data>/chat-index.json`, outside `chats/` so backups,
//! restores and LOCAL never see it). Each entry remembers the size and last-change time of the
//! file it was made from; a list reads the folder (names, sizes and times only, no file is
//! opened) and re-reads exactly the files whose size or time differ, that are new, or whose
//! entry was made too soon after the file changed to be sure (the "racy" rule below). Entries
//! for files that are gone are dropped. So a missing, stale or old index costs time, never
//! correctness.
//!
//! - **Damage is detected, never trusted.** The saved index carries a format name, a version and
//!   a checksum (FNV-1a 64 over its entries). A file that is not JSON, has another shape, fails
//!   the checksum or comes from a newer version is ignored and rebuilt from the chat files.
//! - **Saved like a chat.** Written with [`crate::write_atomic`] (flushed to the disk, then
//!   renamed over the old one), so a crash leaves the old index or the new one, whole. The
//!   start-up sweep removes a temporary file a crash left behind (it sweeps the data folder).
//! - **A newer version's index is left alone.** It is not trusted and not overwritten: this
//!   build keeps its index in memory only.
//! - **Read-only chats** (from a newer Observatory) are listed with `read_only`, as before.
//! - **Damaged chat files** are remembered as unreadable (so an unchanged damaged file is not
//!   re-read on every list) and are left out of the list, as before.
//! - **The racy rule.** A file changed within [`RACY_NS`] of when its entry was made could change
//!   again with the same size and time on a file system with coarse times (FAT: 2 s), so such an
//!   entry is re-checked next time. Entries this store wrote itself are exact.
//!
//! Saving the index is throttled ([`WRITE_EVERY`]): a list writes it when entries changed and the
//! last write is older than that (or there was none yet), and [`crate::ChatStore::flush_index`]
//! writes it at once (the app calls it when it closes). A stale saved index is only slower.

use crate::chat::{Chat, ChatSummary};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The index's file name, in the data folder (beside `chats/`).
pub const INDEX_FILE: &str = "chat-index.json";
const FORMAT: &str = "observatory-chat-index";
/// The index format this build reads and writes.
pub const INDEX_VERSION: u64 = 1;
/// A file changed less than this long before its entry was made is re-checked (FAT keeps
/// times to 2 s).
pub const RACY_NS: u64 = 2_000_000_000;
/// How often, at most, a list saves a changed index.
pub const WRITE_EVERY: Duration = Duration::from_secs(30);

/// The list fields of one chat, as the index keeps them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Row {
    title: String,
    model: String,
    updated_at: String,
    created_at: String,
    message_count: usize,
    pinned: bool,
    read_only: bool,
}

/// One chat file: its size and change time when it was read, when that was, and its row
/// (`None`: the file is not a readable chat, so the list leaves it out).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    id: String,
    len: u64,
    modified_ns: u64,
    checked_ns: u64,
    row: Option<Row>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IndexFile {
    format: String,
    version: u64,
    checksum: String,
    entries: Vec<Entry>,
}

/// What happened to the saved index when it was last loaded or written (for diagnostics and
/// tests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexHealth {
    /// Not loaded yet (no list since the store opened).
    NotLoaded,
    /// There was no saved index: it was built from the chat files.
    Missing,
    /// The saved index was read and checked.
    Loaded,
    /// The saved index was damaged (the reason says how) and was rebuilt.
    Damaged(String),
    /// The saved index is from a newer version: kept in memory only, never overwritten.
    Newer(u64),
    /// The index could not be saved (the reason says why); the list still works.
    NotSaved(String),
}

/// One chat file as the folder lists it.
#[derive(Clone, Debug)]
pub(crate) struct FileStat {
    pub id: String,
    pub len: u64,
    pub modified_ns: u64,
}

struct Cached {
    entry: Entry,
    /// Written by this store, so exact (the racy rule does not apply).
    own: bool,
    /// When this entry was put in (see `State::stamp`).
    stamp: u64,
}

struct State {
    loaded: bool,
    entries: HashMap<String, Cached>,
    dirty: bool,
    last_write: Option<Instant>,
    health: IndexHealth,
    /// Counts changes, so a list never replaces an entry a save put in after the list began.
    stamp: u64,
    /// A newer version's index is never overwritten.
    write_allowed: bool,
}

pub(crate) struct ChatIndex {
    path: PathBuf,
    state: Mutex<State>,
}

impl std::fmt::Debug for ChatIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatIndex")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// FNV-1a, 64 bits (damage detection only, not security).
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn checksum_of(entries: &[Entry]) -> String {
    let text = serde_json::to_string(entries).unwrap_or_default();
    format!("fnv1a64:{:016x}", fnv1a64(text.as_bytes()))
}

/// Nanoseconds since 1970 of a time (0 when unknown or before 1970).
pub(crate) fn ns_of(time: io::Result<SystemTime>) -> u64 {
    time.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
}

fn now_ns() -> u64 {
    ns_of(Ok(SystemTime::now()))
}

fn row_of(summary: &ChatSummary) -> Row {
    Row {
        title: summary.title.clone(),
        model: summary.model.clone(),
        updated_at: summary.updated_at.clone(),
        created_at: summary.created_at.clone(),
        message_count: summary.message_count,
        pinned: summary.pinned,
        read_only: summary.read_only,
    }
}

fn summary_of(id: &str, row: &Row) -> ChatSummary {
    ChatSummary {
        id: id.to_owned(),
        title: row.title.clone(),
        model: row.model.clone(),
        updated_at: row.updated_at.clone(),
        created_at: row.created_at.clone(),
        message_count: row.message_count,
        snippet: None,
        pinned: row.pinned,
        read_only: row.read_only,
    }
}

fn relock<'a, T>(
    r: Result<MutexGuard<'a, T>, std::sync::PoisonError<MutexGuard<'a, T>>>,
) -> MutexGuard<'a, T> {
    r.unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Reads and checks a saved index.
fn load(path: &Path) -> (HashMap<String, Cached>, IndexHealth, bool) {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return (HashMap::new(), IndexHealth::Missing, true);
        }
        Err(e) => {
            return (
                HashMap::new(),
                IndexHealth::Damaged(format!("it could not be read ({e})")),
                true,
            );
        }
    };
    let damaged = |why: String| (HashMap::new(), IndexHealth::Damaged(why), true);
    // A newer version is recognised before the shape is checked (its shape may differ).
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes)
        && v.get("format").and_then(serde_json::Value::as_str) == Some(FORMAT)
        && let Some(n) = v.get("version").and_then(serde_json::Value::as_u64)
        && n > INDEX_VERSION
    {
        return (HashMap::new(), IndexHealth::Newer(n), false);
    }
    let file: IndexFile = match serde_json::from_slice(&bytes) {
        Ok(f) => f,
        Err(e) => return damaged(format!("it is not a readable index ({e})")),
    };
    if file.format != FORMAT || file.version != INDEX_VERSION {
        return damaged("it has another format or version".to_owned());
    }
    if checksum_of(&file.entries) != file.checksum {
        return damaged("its checksum does not match".to_owned());
    }
    let mut entries = HashMap::with_capacity(file.entries.len());
    for entry in file.entries {
        if !crate::ids::is_valid_chat_id(&entry.id) {
            return damaged("it names a file that is not a chat".to_owned());
        }
        entries.insert(
            entry.id.clone(),
            Cached {
                entry,
                own: false,
                stamp: 0,
            },
        );
    }
    (entries, IndexHealth::Loaded, true)
}

impl ChatIndex {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            state: Mutex::new(State {
                loaded: false,
                entries: HashMap::new(),
                dirty: false,
                last_write: None,
                health: IndexHealth::NotLoaded,
                stamp: 0,
                write_allowed: true,
            }),
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn health(&self) -> IndexHealth {
        relock(self.state.lock()).health.clone()
    }

    fn lock_loaded(&self) -> MutexGuard<'_, State> {
        let mut state = relock(self.state.lock());
        if !state.loaded {
            let (entries, health, write_allowed) = load(&self.path);
            state.entries = entries;
            state.dirty = !matches!(health, IndexHealth::Loaded);
            state.health = health;
            state.write_allowed = write_allowed;
            state.loaded = true;
        }
        state
    }

    /// The chat list: `files` are the chat files the folder holds (sorted by id); `read` reads
    /// one (its summary, or `None` when it is not a readable chat with that id). Only files
    /// whose entry is missing or out of date are read, without holding the index lock.
    pub(crate) fn list(
        &self,
        files: &[FileStat],
        read: impl Fn(&str) -> Option<ChatSummary>,
    ) -> Vec<ChatSummary> {
        let checked_ns = now_ns();
        let (stale, started): (Vec<&FileStat>, u64) = {
            let state = self.lock_loaded();
            let stale = files
                .iter()
                .filter(|f| match state.entries.get(&f.id) {
                    Some(c) => !fresh(c, f),
                    None => true,
                })
                .collect();
            (stale, state.stamp)
        };
        let fresh_entries: Vec<Entry> = stale
            .into_iter()
            .map(|f| Entry {
                id: f.id.clone(),
                len: f.len,
                modified_ns: f.modified_ns,
                checked_ns,
                row: read(&f.id).map(|s| row_of(&s)),
            })
            .collect();
        let mut state = self.lock_loaded();
        for entry in fresh_entries {
            // A save that happened while the files were read is newer: keep it.
            if state
                .entries
                .get(&entry.id)
                .is_some_and(|c| c.stamp > started)
            {
                continue;
            }
            state.stamp += 1;
            let stamp = state.stamp;
            state.entries.insert(
                entry.id.clone(),
                Cached {
                    entry,
                    own: false,
                    stamp,
                },
            );
            state.dirty = true;
        }
        let present: std::collections::HashSet<&str> =
            files.iter().map(|f| f.id.as_str()).collect();
        let before = state.entries.len();
        state
            .entries
            .retain(|id, c| present.contains(id.as_str()) || c.stamp > started);
        if state.entries.len() != before {
            state.dirty = true;
        }
        let list: Vec<ChatSummary> = files
            .iter()
            .filter_map(|f| {
                let c = state.entries.get(&f.id)?;
                Some(summary_of(&f.id, c.entry.row.as_ref()?))
            })
            .collect();
        let due = state.last_write.is_none_or(|t| t.elapsed() >= WRITE_EVERY);
        if state.dirty && due {
            self.write_locked(&mut state);
        }
        list
    }

    /// This store saved `chat` to its file (`meta`: the file's metadata after the save).
    pub(crate) fn saved(&self, chat: &Chat, meta: Option<fs::Metadata>) {
        let mut state = self.lock_loaded();
        let id = chat.id().to_owned();
        let Some(meta) = meta else {
            state.entries.remove(&id);
            state.dirty = true;
            return;
        };
        state.stamp += 1;
        let stamp = state.stamp;
        state.entries.insert(
            id.clone(),
            Cached {
                entry: Entry {
                    id,
                    len: meta.len(),
                    modified_ns: ns_of(meta.modified()),
                    checked_ns: now_ns(),
                    row: Some(row_of(&chat.summary())),
                },
                own: true,
                stamp,
            },
        );
        state.dirty = true;
    }

    /// The chat's file changed in a way this store did not parse (or is gone): forget it, so
    /// the next list reads it (or leaves it out).
    pub(crate) fn forget(&self, id: &str) {
        let mut state = self.lock_loaded();
        state.stamp += 1;
        if state.entries.remove(id).is_some() {
            state.dirty = true;
        }
    }

    /// Saves the index now if it changed.
    pub(crate) fn flush(&self) {
        let mut state = relock(self.state.lock());
        if state.loaded && state.dirty {
            self.write_locked(&mut state);
        }
    }

    fn write_locked(&self, state: &mut State) {
        if !state.write_allowed {
            state.dirty = false;
            return;
        }
        let mut entries: Vec<Entry> = state.entries.values().map(|c| c.entry.clone()).collect();
        entries.sort_by(|a, b| a.id.cmp(&b.id));
        let file = IndexFile {
            format: FORMAT.to_owned(),
            version: INDEX_VERSION,
            checksum: checksum_of(&entries),
            entries,
        };
        let text = serde_json::to_string(&file).unwrap_or_default();
        state.last_write = Some(Instant::now());
        match crate::store::write_atomic(&self.path, text.as_bytes()) {
            Ok(()) => {
                state.dirty = false;
                if matches!(state.health, IndexHealth::NotSaved(_)) {
                    state.health = IndexHealth::Loaded;
                }
            }
            Err(e) => state.health = IndexHealth::NotSaved(e.to_string()),
        }
    }
}

/// Whether an entry still describes the file as the folder lists it now.
fn fresh(c: &Cached, f: &FileStat) -> bool {
    c.entry.len == f.len
        && c.entry.modified_ns == f.modified_ns
        && f.modified_ns != 0
        && (c.own || c.entry.checked_ns >= f.modified_ns.saturating_add(RACY_NS))
}
