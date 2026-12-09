//! The chat folder: `<data>/chats/<id>.json`, one file per chat, as LOCAL's
//! `server/storage/chats.js` and `files.js` keep it.

use crate::chat::{Chat, ChatSummary, Message};
use crate::error::{ChatError, Result};
use crate::ids::{
    is_valid_chat_id, iso_timestamp, js_collapse_spaces, js_trim, new_chat_id, now_iso, random_u64,
};
use crate::index::{ChatIndex, FileStat, INDEX_FILE, IndexHealth, ns_of};
use crate::local_v1::{self, VersionCheck};
use std::collections::HashSet;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, SystemTime};

/// How much text a search snippet keeps on each side of the match (UTF-16 units).
const SNIPPET_RADIUS: usize = 40;

/// Chats on disk. Safe to share between threads; writes to one chat never overlap.
#[derive(Debug)]
pub struct ChatStore {
    dir: PathBuf,
    locks: ChatLocks,
    /// S6a: what the list needs for each chat (`<data>/chat-index.json`; see `index.rs`).
    index: ChatIndex,
    /// S6a: bumped by each cancellable search; an older search stops at its next file.
    search_gen: AtomicU64,
    /// Tests: how many chat files the list has read.
    #[cfg(test)]
    pub(crate) list_reads: std::sync::atomic::AtomicUsize,
}

impl ChatStore {
    /// Opens (and creates if needed) the `chats` folder inside `data_dir`.
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self> {
        let dir = data_dir.as_ref().join("chats");
        fs::create_dir_all(&dir).map_err(|e| ChatError::io("create the chats folder", &dir, e))?;
        Ok(Self {
            dir,
            locks: ChatLocks::default(),
            index: ChatIndex::new(data_dir.as_ref().join(INDEX_FILE)),
            search_gen: AtomicU64::new(0),
            #[cfg(test)]
            list_reads: Default::default(),
        })
    }

    /// S6a: where the chat index is saved (`<data>/chat-index.json`).
    pub fn index_path(&self) -> &Path {
        self.index.path()
    }

    /// S6a: what happened to the saved chat index when it was last read or written.
    pub fn index_health(&self) -> IndexHealth {
        self.index.health()
    }

    /// S6a: saves the chat index now if it changed (the app calls this when it closes; lists
    /// save it at most every 30 s). The index is a cache: a failure here costs only time.
    pub fn flush_index(&self) {
        self.index.flush();
    }

    /// Tells the index this store just saved `chat` at `file`.
    fn note_saved(&self, file: &Path, chat: &Chat) {
        self.index.saved(chat, fs::metadata(file).ok());
    }

    /// The `chats` folder itself.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file for `id`. The id is checked first, so a name can never leave the folder.
    fn file(&self, id: &str) -> Result<PathBuf> {
        if !is_valid_chat_id(id) {
            return Err(ChatError::InvalidId(id.to_owned()));
        }
        Ok(self.dir.join(format!("{id}.json")))
    }

    /// Creates and saves a new empty chat titled `New chat`.
    pub fn create(&self, model: &str) -> Result<Chat> {
        loop {
            let id = new_chat_id();
            let file = self.file(&id)?;
            let _lock = self.locks.lock(&id);
            // A clash is next to impossible, but never overwrite a chat.
            if file.exists() {
                continue;
            }
            let chat = Chat::new(&id, model, &now_iso());
            write_atomic(&file, chat_text_to_save(&file, &chat)?.as_bytes())?;
            self.note_saved(&file, &chat);
            return Ok(chat);
        }
    }

    /// The chat, or `None` if there is no such chat. A damaged file is an error.
    pub fn get(&self, id: &str) -> Result<Option<Chat>> {
        read_chat(&self.file(id)?)
    }

    /// Reads, changes and saves a chat under its lock, setting `updatedAt`. `change` may return
    /// `false` to skip saving; the chat is still returned. `None` if there is no such chat. A
    /// chat from a newer Observatory is refused ([`ChatError::ReadOnly`]) before `change` runs.
    pub fn update(&self, id: &str, change: impl FnOnce(&mut Chat) -> bool) -> Result<Option<Chat>> {
        self.update_inner(id, true, change)
    }

    /// [`ChatStore::update`] without moving `updatedAt` (S6a: switching to another version of a
    /// message shows other saved messages; it adds nothing, so the chat keeps its place in time).
    pub fn update_keep_time(
        &self,
        id: &str,
        change: impl FnOnce(&mut Chat) -> bool,
    ) -> Result<Option<Chat>> {
        self.update_inner(id, false, change)
    }

    fn update_inner(
        &self,
        id: &str,
        touch: bool,
        change: impl FnOnce(&mut Chat) -> bool,
    ) -> Result<Option<Chat>> {
        let file = self.file(id)?;
        let _lock = self.locks.lock(id);
        let Some(mut chat) = read_chat(&file)? else {
            return Ok(None);
        };
        // A chat from a newer Observatory is refused before the change runs, so it is never
        // changed (or saved over), and the caller learns why.
        refuse_read_only(local_v1::chat_version(&chat), &file)?;
        if !change(&mut chat) {
            return Ok(Some(chat));
        }
        if touch {
            chat.set_updated_at(&now_iso());
        }
        write_atomic(&file, chat_text_to_save(&file, &chat)?.as_bytes())?;
        self.note_saved(&file, &chat);
        Ok(Some(chat))
    }

    /// Pins or unpins a chat (Observatory's own `pinned` key; unpinning removes it). Unlike
    /// [`ChatStore::update`] this keeps `updatedAt`, so pinning never moves a chat in time.
    /// `None` if there is no such chat.
    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<Option<Chat>> {
        let file = self.file(id)?;
        let _lock = self.locks.lock(id);
        let Some(mut chat) = read_chat(&file)? else {
            return Ok(None);
        };
        if chat.pinned() == pinned {
            return Ok(Some(chat));
        }
        refuse_read_only(local_v1::chat_version(&chat), &file)?;
        if pinned {
            chat.set("pinned", true);
        } else {
            chat.remove("pinned");
        }
        write_atomic(&file, chat_text_to_save(&file, &chat)?.as_bytes())?;
        self.note_saved(&file, &chat);
        Ok(Some(chat))
    }

    /// The chat file's bytes exactly as stored (for an export). `None` if there is no such chat.
    pub fn raw_bytes(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let file = self.file(id)?;
        let _lock = self.locks.lock(id);
        match fs::read(&file) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(ChatError::io("read", &file, e)),
        }
    }

    /// Sets a title the user chose (trimmed); later messages will not replace it.
    pub fn rename(&self, id: &str, title: &str) -> Result<Option<Chat>> {
        self.update(id, |chat| {
            chat.set_title(js_trim(title));
            chat.set_title_set_by_user(true);
            true
        })
    }

    /// Deletes a chat. `false` if it did not exist.
    pub fn delete(&self, id: &str) -> Result<bool> {
        let file = self.file(id)?;
        let _lock = self.locks.lock(id);
        let removed = match fs::remove_file(&file) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(ChatError::io("delete", &file, e)),
        };
        self.index.forget(id);
        removed
    }

    /// Deletes every chat and returns how many were deleted.
    pub fn delete_all(&self) -> Result<usize> {
        let mut count = 0;
        for id in self.all_ids()? {
            if self.delete(&id)? {
                count += 1;
            }
        }
        Ok(count)
    }

    /// Adds a message to the end of a chat. `None` if there is no such chat.
    pub fn append_message(&self, id: &str, message: Message) -> Result<Option<Chat>> {
        self.update(id, |chat| {
            chat.messages_mut().push(message);
            true
        })
    }

    /// Changes the message with `message_id`. `None` if there is no such chat.
    pub fn update_message(
        &self,
        id: &str,
        message_id: &str,
        change: impl FnOnce(&mut Message),
    ) -> Result<Option<Chat>> {
        self.change_message(
            id,
            message_id,
            |messages| messages.iter_mut().find(|m| m.id() == message_id),
            change,
        )
    }

    /// Changes the last message. `None` if there is no such chat.
    pub fn update_last_message(
        &self,
        id: &str,
        change: impl FnOnce(&mut Message),
    ) -> Result<Option<Chat>> {
        self.change_message(id, "", |messages| messages.last_mut(), change)
    }

    fn change_message(
        &self,
        id: &str,
        message_id: &str,
        pick: impl FnOnce(&mut Vec<Message>) -> Option<&mut Message>,
        change: impl FnOnce(&mut Message),
    ) -> Result<Option<Chat>> {
        let mut found = false;
        let chat = self.update(id, |chat| match pick(chat.messages_mut()) {
            Some(message) => {
                change(message);
                found = true;
                true
            }
            None => false,
        })?;
        if chat.is_some() && !found {
            return Err(ChatError::MessageNotFound {
                chat_id: id.to_owned(),
                message_id: message_id.to_owned(),
            });
        }
        Ok(chat)
    }

    // ---- S3: trash, backup and smart import (all under the chat's lock) -------------------

    /// Every chat id with a file in the folder, in file-name order (readable or not).
    pub fn ids(&self) -> Result<Vec<String>> {
        self.all_ids()
    }

    /// Runs `f` with the chat's file path while holding that chat's lock, so no save of this
    /// chat (through this store) can happen meanwhile. Used to copy a chat consistently.
    pub fn with_chat_lock<T>(&self, id: &str, f: impl FnOnce(&Path) -> T) -> Result<T> {
        let file = self.file(id)?;
        let _lock = self.locks.lock(id);
        Ok(f(&file))
    }

    /// Moves the chat's file to `to` (the trash), under its lock. `false` if there was no such
    /// chat. Nothing is deleted.
    pub fn move_out(&self, id: &str, to: &Path) -> Result<bool> {
        let file = self.file(id)?;
        let _lock = self.locks.lock(id);
        if fs::symlink_metadata(&file).is_err() {
            return Ok(false);
        }
        if fs::symlink_metadata(to).is_ok() {
            return Err(ChatError::io(
                "move",
                &file,
                io::Error::new(io::ErrorKind::AlreadyExists, "the target already exists"),
            ));
        }
        let moved = fs::rename(&file, to).map_err(|e| ChatError::io("move", &file, e));
        self.index.forget(id);
        moved?;
        Ok(true)
    }

    /// Moves a chat file back from `from` (the trash) as chat `id`, under its lock. Refused
    /// ([`io::ErrorKind::AlreadyExists`]) when a chat with that id is already here: nothing is
    /// ever overwritten.
    pub fn move_in(&self, id: &str, from: &Path) -> Result<()> {
        let file = self.file(id)?;
        let _lock = self.locks.lock(id);
        if fs::symlink_metadata(&file).is_ok() {
            return Err(ChatError::io(
                "restore",
                &file,
                io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "a chat with this id is already here",
                ),
            ));
        }
        let moved = fs::rename(from, &file).map_err(|e| ChatError::io("restore", &file, e));
        self.index.forget(id);
        moved
    }

    /// Writes a new chat file with exactly `bytes`, under its lock. `false` (and nothing
    /// written) when a chat with that id is already here.
    pub fn insert_new(&self, id: &str, bytes: &[u8]) -> Result<bool> {
        let file = self.file(id)?;
        let _lock = self.locks.lock(id);
        if fs::symlink_metadata(&file).is_ok() {
            return Ok(false);
        }
        if bytes.len() as u64 > MAX_CHAT_FILE_BYTES {
            return Err(ChatError::TooLarge {
                path: file,
                len: bytes.len() as u64,
                versions: false,
            });
        }
        let written = write_atomic(&file, bytes);
        self.index.forget(id);
        written?;
        Ok(true)
    }

    /// Chat ids with a file in the folder, in file-name order. Other files are ignored.
    fn all_ids(&self) -> Result<Vec<String>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(ChatError::io("read the chats folder", &self.dir, e)),
        };
        let mut ids: Vec<String> = entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter_map(|name| Some(name.strip_suffix(".json")?.to_owned()))
            .filter(|id| is_valid_chat_id(id))
            .collect();
        ids.sort();
        Ok(ids)
    }

    /// Chat files that could not be read, so they are missing from [`Self::list`]: damaged or
    /// unreadable files, files over the size limit, and files whose inner id does not match
    /// their name. Chats from a newer Observatory are not here: they are listed, read-only.
    pub fn damaged(&self) -> Result<Vec<DamagedChat>> {
        let mut out = Vec::new();
        for id in self.all_ids()? {
            let file = self.file(&id)?;
            let reason = match read_chat(&file) {
                Ok(Some(chat)) if chat.id() == id => continue,
                Ok(None) => continue, // removed meanwhile
                Ok(Some(_)) => "the id inside does not match the file name".to_owned(),
                Err(ChatError::Damaged { reason, .. }) => reason,
                Err(ChatError::Io { source, .. }) => format!("could not be read ({source})"),
                Err(other) => other.to_string(),
            };
            let meta = fs::symlink_metadata(&file).ok();
            out.push(DamagedChat {
                file: format!("{id}.json"),
                reason,
                bytes: meta.as_ref().map_or(0, fs::Metadata::len),
                modified: meta.and_then(|m| m.modified().ok()).map(iso_timestamp),
            });
        }
        Ok(out)
    }

    /// Moves a damaged chat file (named as [`Self::damaged`] names it) into `chats/damaged/`,
    /// where the list no longer looks. Nothing is deleted, and a file that reads as a chat is
    /// refused. Returns the new path.
    pub fn move_aside(&self, file_name: &str) -> Result<PathBuf> {
        let Some(id) = file_name
            .strip_suffix(".json")
            .filter(|id| is_valid_chat_id(id))
        else {
            return Err(ChatError::InvalidId(file_name.to_owned()));
        };
        let file = self.file(id)?;
        let _lock = self.locks.lock(id);
        match read_chat(&file) {
            Ok(None) => {
                return Err(ChatError::io(
                    "move aside",
                    &file,
                    io::Error::new(io::ErrorKind::NotFound, "the file is no longer there"),
                ));
            }
            Ok(Some(chat)) if chat.id() == id => {
                return Err(ChatError::io(
                    "move aside",
                    &file,
                    io::Error::other("it reads as a chat, so it is not damaged"),
                ));
            }
            _ => {}
        }
        let aside = self.damaged_dir();
        fs::create_dir_all(&aside)
            .map_err(|e| ChatError::io("create the folder for damaged chats", &aside, e))?;
        let target = unused_name(&aside, id, "json");
        let moved = fs::rename(&file, &target).map_err(|e| ChatError::io("move aside", &file, e));
        self.index.forget(id);
        moved?;
        Ok(target)
    }

    /// The folder [`Self::move_aside`] moves damaged chat files into.
    pub fn damaged_dir(&self) -> PathBuf {
        self.dir.join(DAMAGED_DIR)
    }

    /// Every chat, newest first by `updatedAt`. Damaged or unreadable files, and files whose
    /// inner id does not match their name, are left out (see [`Self::damaged`]).
    ///
    /// S6a: served from the chat index; only chat files that changed since they were indexed
    /// are read (see `index.rs`).
    pub fn list(&self) -> Result<Vec<ChatSummary>> {
        let files = self.scan()?;
        let mut list = self.index.list(&files, |id| {
            #[cfg(test)]
            self.list_reads.fetch_add(1, Ordering::SeqCst);
            let chat = read_chat(&self.file(id).ok()?).ok()??;
            (chat.id() == id).then(|| chat.summary())
        });
        newest_first(&mut list);
        Ok(list)
    }

    /// The chat files in the folder with their sizes and change times, in file-name order. Only
    /// the folder is read (no chat file is opened).
    fn scan(&self) -> Result<Vec<FileStat>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(ChatError::io("read the chats folder", &self.dir, e)),
        };
        let mut files: Vec<FileStat> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name().into_string().ok()?;
                let id = name.strip_suffix(".json")?;
                if !is_valid_chat_id(id) {
                    return None;
                }
                let meta = entry.metadata().ok()?;
                Some(FileStat {
                    id: id.to_owned(),
                    len: meta.len(),
                    modified_ns: ns_of(meta.modified()),
                })
            })
            .collect();
        files.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(files)
    }

    /// Chats whose title or any message contains `query` (ignoring case), newest first.
    /// A message match carries a snippet from the first message that matches. An empty query
    /// gives the plain list.
    pub fn search(&self, query: &str) -> Result<Vec<ChatSummary>> {
        let q = js_trim(query).to_lowercase();
        if q.is_empty() {
            return self.list();
        }
        Ok(self.search_files(&q, None)?.unwrap_or_default())
    }

    /// [`Self::search`] that a newer cancellable search stops (review 04 F3): `None` when it was
    /// overtaken. Files are read one at a time, so memory stays flat.
    pub fn search_cancellable(&self, query: &str) -> Result<Option<Vec<ChatSummary>>> {
        let q = js_trim(query).to_lowercase();
        if q.is_empty() {
            return self.list().map(Some);
        }
        let mine = self.search_gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.search_files(&q, Some(mine))
    }

    /// A search started with an older generation (as if a newer one had begun meanwhile).
    #[cfg(test)]
    pub(crate) fn search_overtaken_for_test(&self, query: &str) -> Option<Vec<ChatSummary>> {
        let old = self.search_gen.load(Ordering::SeqCst).wrapping_sub(1);
        self.search_files(&js_trim(query).to_lowercase(), Some(old))
            .unwrap()
    }

    fn search_files(&self, q: &str, generation: Option<u64>) -> Result<Option<Vec<ChatSummary>>> {
        let mut results = Vec::new();
        for id in self.all_ids()? {
            if generation.is_some_and(|g| self.search_gen.load(Ordering::SeqCst) != g) {
                return Ok(None);
            }
            let Ok(Some(chat)) = read_chat(&self.file(&id)?) else {
                continue;
            };
            if chat.id() != id {
                continue;
            }
            let in_title = chat.title().to_lowercase().contains(q);
            let snippet = chat.messages().iter().find_map(|m| snippet(m.content(), q));
            if in_title || snippet.is_some() {
                results.push(ChatSummary {
                    snippet,
                    ..chat.summary()
                });
            }
        }
        newest_first(&mut results);
        Ok(Some(results))
    }

    /// Copies LOCAL-format chat files from `source_dir` (a LOCAL `chats` folder) into this
    /// store, byte for byte. Never changes the source. Chats already here are left alone, and
    /// damaged files are skipped; the report lists both.
    pub fn import_from(&self, source_dir: impl AsRef<Path>) -> Result<ImportReport> {
        self.import_with(source_dir.as_ref(), false)
    }

    /// What [`Self::import_from`] would do, without writing anything: the same checks and the
    /// same report, file by file. The source is only read.
    pub fn import_dry_run(&self, source_dir: impl AsRef<Path>) -> Result<ImportReport> {
        self.import_with(source_dir.as_ref(), true)
    }

    fn import_with(&self, source_dir: &Path, dry_run: bool) -> Result<ImportReport> {
        check_import_folder(source_dir)?;
        let entries = fs::read_dir(source_dir)
            .map_err(|e| ChatError::io("read the folder to import from", source_dir, e))?;
        let mut names: Vec<String> = Vec::new();
        let mut report = ImportReport::default();
        for entry in entries {
            let entry = entry
                .map_err(|e| ChatError::io("read the folder to import from", source_dir, e))?;
            match entry.file_name().into_string() {
                Ok(name) => names.push(name),
                Err(name) => report.ignored.push(name.to_string_lossy().into_owned()),
            }
        }
        names.sort();
        for name in names {
            let Some(id) = name.strip_suffix(".json").filter(|id| is_valid_chat_id(id)) else {
                report.ignored.push(name);
                continue;
            };
            let path = source_dir.join(&name);
            let skip = |reason: String| SkippedFile {
                file: name.clone(),
                reason,
            };
            // Security review 2026-12-09: links are never followed, and size is capped.
            if let Some(reason) = not_plain_file(&path) {
                report.skipped_damaged.push(skip(reason));
                continue;
            }
            let bytes = match read_capped(&path, MAX_CHAT_FILE_BYTES) {
                Ok(bytes) => bytes,
                Err(CappedError::TooBig(len)) => {
                    report.skipped_damaged.push(skip(too_big_reason(len)));
                    continue;
                }
                Err(CappedError::Io(e)) => {
                    report
                        .skipped_damaged
                        .push(skip(format!("could not be read ({e})")));
                    continue;
                }
            };
            match local_v1::decode_chat(&bytes) {
                Ok(chat) if chat.id() == id => {}
                Ok(_) => {
                    report.skipped_damaged.push(skip(
                        "the id inside does not match the file name".to_owned(),
                    ));
                    continue;
                }
                Err(reason) => {
                    report.skipped_damaged.push(skip(reason));
                    continue;
                }
            }
            let target = self.file(id)?;
            let _lock = self.locks.lock(id);
            if target.exists() {
                report.skipped_existing.push(id.to_owned());
                continue;
            }
            if !dry_run {
                let written = write_atomic(&target, &bytes);
                self.index.forget(id);
                written?;
            }
            report.imported.push(id.to_owned());
        }
        Ok(report)
    }
}

/// What [`ChatStore::import_from`] did, file by file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Ids copied into the store (in a dry run: the ids that would be copied).
    pub imported: Vec<String>,
    /// Ids already in the store, left as they were.
    pub skipped_existing: Vec<String>,
    /// Chat files that could not be read or are not valid chats.
    pub skipped_damaged: Vec<SkippedFile>,
    /// Files that are not chat files (other names, temporary files).
    pub ignored: Vec<String>,
}

/// A chat file [`ChatStore::list`] had to leave out, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DamagedChat {
    /// The file name inside the `chats` folder (`<id>.json`).
    pub file: String,
    pub reason: String,
    pub bytes: u64,
    /// When the file was last changed (`toISOString()` format), if known.
    pub modified: Option<String>,
}

/// Where damaged chat files are moved: inside `chats`, but outside the `<id>.json` pattern.
const DAMAGED_DIR: &str = "damaged";

/// `<dir>/<stem>.<ext>`, or `<stem>-2.<ext>`, `-3`, ... if that name is taken.
pub(crate) fn unused_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut n = 1u32;
    loop {
        let name = if n == 1 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem}-{n}.{ext}")
        };
        let path = dir.join(name);
        if fs::symlink_metadata(&path).is_err() {
            return path;
        }
        n += 1;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedFile {
    pub file: String,
    pub reason: String,
}

/// Newest `updatedAt` first. Equal times keep file-name order.
fn newest_first(list: &mut [ChatSummary]) {
    list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
}

/// LOCAL's search snippet, counted in UTF-16 units as JavaScript counts: the match with up to
/// 40 characters either side, white space collapsed, and `...` where text was cut.
pub(crate) fn snippet(content: &str, q_lower: &str) -> Option<String> {
    let haystack = content.to_lowercase();
    let at = haystack.find(q_lower)?;
    let idx = haystack[..at].encode_utf16().count();
    let q_len = q_lower.encode_utf16().count();
    let units: Vec<u16> = content.encode_utf16().collect();
    let start = idx.saturating_sub(SNIPPET_RADIUS);
    let end = units.len().min(idx + q_len + SNIPPET_RADIUS);
    let middle = String::from_utf16_lossy(&units[start.min(end)..end]);
    Some(format!(
        "{}{}{}",
        if start > 0 { "..." } else { "" },
        js_collapse_spaces(&middle),
        if end < units.len() { "..." } else { "" }
    ))
}

// ---- security review 2026-12-09 -----------------------------------------------------------

/// A chat file bigger than this counts as damaged (its reason says so): reading it would hold
/// up the chat list. The app's own chats are far smaller (attached files live in `uploads`).
pub const MAX_CHAT_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// A symbolic link, a junction or any other reparse point. `meta` must come from
/// `symlink_metadata`. Imports never follow one (the folder being read is not ours).
pub(crate) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_type().is_symlink() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    // S9: Linux has only symbolic links.
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// Refuses an import source folder that is itself a link.
pub(crate) fn check_import_folder(source: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(source)
        .map_err(|e| ChatError::io("read the folder to import from", source, e))?;
    if is_link(&meta) {
        return Err(ChatError::io(
            "read the folder to import from",
            source,
            io::Error::other("it is a link (shortcut), and links are never followed"),
        ));
    }
    Ok(())
}

/// Why a file in an import source is not a plain file (a link, a folder), if it is not.
pub(crate) fn not_plain_file(path: &Path) -> Option<String> {
    match fs::symlink_metadata(path) {
        Err(e) => Some(format!("could not be read ({e})")),
        Ok(m) if is_link(&m) => {
            Some("it is a link (shortcut), and links are never followed".to_owned())
        }
        Ok(m) if !m.is_file() => Some("it is not a file".to_owned()),
        Ok(_) => None,
    }
}

/// Why reading a chat file with [`read_capped`] failed.
pub(crate) enum CappedError {
    Io(io::Error),
    TooBig(u64),
}

/// Reads a file of at most `max` bytes, never more (the size is checked while reading too).
pub(crate) fn read_capped(path: &Path, max: u64) -> std::result::Result<Vec<u8>, CappedError> {
    use std::io::Read;
    let file = fs::File::open(path).map_err(CappedError::Io)?;
    let len = file.metadata().map_err(CappedError::Io)?.len();
    if len > max {
        return Err(CappedError::TooBig(len));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(CappedError::Io)?;
    if bytes.len() as u64 > max {
        return Err(CappedError::TooBig(bytes.len() as u64));
    }
    Ok(bytes)
}

/// S6a: the text to save for `chat`, or [`ChatError::TooLarge`] (nothing written) when the file
/// would pass [`MAX_CHAT_FILE_BYTES`] and so could not be read back. Every save goes through here.
fn chat_text_to_save(file: &Path, chat: &Chat) -> Result<String> {
    let text = chat.to_json_string();
    let len = text.len() as u64;
    if len > MAX_CHAT_FILE_BYTES {
        return Err(ChatError::TooLarge {
            path: file.to_owned(),
            len,
            versions: chat.branch_count() > 0,
        });
    }
    Ok(text)
}

/// The reason given for a chat file over [`MAX_CHAT_FILE_BYTES`].
pub(crate) fn too_big_reason(len: u64) -> String {
    format!(
        "it is {} MB, over the {} MB limit for one chat",
        len.div_ceil(1024 * 1024),
        MAX_CHAT_FILE_BYTES / (1024 * 1024)
    )
}

/// Reads one chat file. `None` if it does not exist.
fn read_chat(path: &Path) -> Result<Option<Chat>> {
    let bytes = match read_capped(path, MAX_CHAT_FILE_BYTES) {
        Ok(bytes) => bytes,
        Err(CappedError::Io(e)) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(CappedError::Io(e)) => return Err(ChatError::io("read", path, e)),
        Err(CappedError::TooBig(len)) => {
            return Err(ChatError::Damaged {
                path: path.to_owned(),
                reason: too_big_reason(len),
            });
        }
    };
    // Like Node's readFile(..., 'utf8'), bad byte sequences become U+FFFD.
    local_v1::decode_chat(&bytes)
        .map(Some)
        .map_err(|reason| ChatError::Damaged {
            path: path.to_owned(),
            reason,
        })
}

/// Refuses to save over a chat this build must not rewrite (D12 version guard).
fn refuse_read_only(version: VersionCheck, path: &Path) -> Result<()> {
    match version {
        VersionCheck::Known => Ok(()),
        VersionCheck::ReadOnly(reason) => Err(ChatError::ReadOnly {
            path: path.to_owned(),
            reason,
        }),
    }
}

/// Writes `bytes` to a temporary file beside `path`, flushes it to the disk, then renames it
/// over `path`, so neither a crash nor a power cut leaves half a file: the old file or the new
/// one is there, whole. On Windows the rename itself is written through to the disk too.
/// Windows can briefly lock a file (antivirus, the search indexer), so the rename is retried
/// a few times, as LOCAL does.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path
        .file_name()
        .map_or_else(Default::default, |n| n.to_string_lossy().into_owned());
    let tmp = path.with_file_name(format!("{name}.{:08x}.tmp", random_u64() as u32));
    if let Err(e) = write_synced(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(ChatError::io("save", path, e));
    }
    #[cfg(any(test, feature = "fault-injection"))]
    if crate::fault::for_path(path) == Some(crate::fault::Fault::CrashBeforeRename) {
        // As if the process died here: the temporary file stays, the target is untouched.
        return Err(ChatError::io(
            "save",
            path,
            io::Error::other("simulated crash before the rename"),
        ));
    }
    let mut attempt = 0;
    loop {
        match rename_durable(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) if attempt < 5 && is_briefly_locked(&e) => {
                attempt += 1;
                thread::sleep(Duration::from_millis(50 * attempt));
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(ChatError::io("save", path, e));
            }
        }
    }
}

/// Creates `tmp` (never over an existing file), writes `bytes` and flushes them to the disk.
fn write_synced(tmp: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(any(test, feature = "fault-injection"))]
    if let Some(crate::fault::Fault::WriteFails(kind)) = crate::fault::for_path(tmp) {
        return Err(crate::fault::error(kind));
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Renames `from` over `to`. On Windows, `MoveFileExW` with `MOVEFILE_WRITE_THROUGH` returns
/// only once the rename is on the disk; if it refuses, std's rename (which can also replace a
/// file another program holds open for reading) is tried instead.
#[cfg(windows)]
fn rename_durable(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain(Some(0)).collect() };
    let (a, b) = (wide(from), wide(to));
    // SAFETY: both are NUL-terminated UTF-16 strings that live until the call returns.
    let ok = unsafe {
        MoveFileExW(
            a.as_ptr(),
            b.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        return Ok(());
    }
    fs::rename(from, to)
}

/// Renames `from` over `to`, then flushes the folder so the rename itself is on the disk.
#[cfg(not(windows))]
fn rename_durable(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)?;
    if let Some(dir) = to.parent()
        && let Ok(d) = fs::File::open(dir)
    {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Whether `name` is a temporary file [`write_atomic`] makes: `<name>.<8 hex>.tmp`.
pub fn is_temp_name(name: &str) -> bool {
    let Some(rest) = name.strip_suffix(".tmp") else {
        return false;
    };
    let Some((stem, hex)) = rest.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty()
        && hex.len() == 8
        && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Removes temporary files [`write_atomic`] left in `dir` (not in its subfolders) when a
/// write was cut short. Only plain files named `<name>.<8 hex>.tmp` and older than `min_age`
/// are touched, so a save running right now is never disturbed. Returns the names removed.
/// A folder that cannot be read gives an empty list.
pub fn sweep_temp_files(dir: &Path, min_age: Duration) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let now = SystemTime::now();
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !is_temp_name(&name) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || is_link(&meta) {
            continue;
        }
        let old_enough = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age >= min_age);
        if old_enough && fs::remove_file(&path).is_ok() {
            removed.push(name);
        }
    }
    removed.sort();
    removed
}

/// LOCAL retries EPERM, EACCES and EBUSY. On Windows these show up as "access denied" and
/// "being used by another process" (sharing or lock violation).
fn is_briefly_locked(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ResourceBusy
    ) || (cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)))
}

/// One lock per chat id, so two writes to the same chat never overlap.
#[derive(Debug, Default)]
struct ChatLocks {
    busy: Mutex<HashSet<String>>,
    freed: Condvar,
}

impl ChatLocks {
    fn lock(&self, id: &str) -> ChatLockGuard<'_> {
        let mut busy = relock(self.busy.lock());
        while busy.contains(id) {
            busy = relock(self.freed.wait(busy));
        }
        busy.insert(id.to_owned());
        ChatLockGuard {
            locks: self,
            id: id.to_owned(),
        }
    }
}

/// A panic while a chat was locked leaves nothing half-changed in the set, so carry on.
fn relock<'a, T>(
    r: std::result::Result<MutexGuard<'a, T>, std::sync::PoisonError<MutexGuard<'a, T>>>,
) -> MutexGuard<'a, T> {
    r.unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct ChatLockGuard<'a> {
    locks: &'a ChatLocks,
    id: String,
}

impl Drop for ChatLockGuard<'_> {
    fn drop(&mut self) {
        relock(self.locks.busy.lock()).remove(&self.id);
        self.locks.freed.notify_all();
    }
}
