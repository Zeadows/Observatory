//! The chat folder: `<data>/chats/<id>.json`, one file per chat, as LOCAL's
//! `server/storage/chats.js` and `files.js` keep it.

use crate::chat::{Chat, ChatSummary, Message};
use crate::error::{ChatError, Result};
use crate::ids::{is_valid_chat_id, js_collapse_spaces, js_trim, new_chat_id, now_iso, random_u64};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

/// How much text a search snippet keeps on each side of the match (UTF-16 units).
const SNIPPET_RADIUS: usize = 40;

/// Chats on disk. Safe to share between threads; writes to one chat never overlap.
#[derive(Debug)]
pub struct ChatStore {
    dir: PathBuf,
    locks: ChatLocks,
}

impl ChatStore {
    /// Opens (and creates if needed) the `chats` folder inside `data_dir`.
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self> {
        let dir = data_dir.as_ref().join("chats");
        fs::create_dir_all(&dir).map_err(|e| ChatError::io("create the chats folder", &dir, e))?;
        Ok(Self {
            dir,
            locks: ChatLocks::default(),
        })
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
            write_atomic(&file, chat.to_json_string().as_bytes())?;
            return Ok(chat);
        }
    }

    /// The chat, or `None` if there is no such chat. A damaged file is an error.
    pub fn get(&self, id: &str) -> Result<Option<Chat>> {
        read_chat(&self.file(id)?)
    }

    /// Reads, changes and saves a chat under its lock, setting `updatedAt`. `change` may return
    /// `false` to skip saving; the chat is still returned. `None` if there is no such chat.
    pub fn update(&self, id: &str, change: impl FnOnce(&mut Chat) -> bool) -> Result<Option<Chat>> {
        let file = self.file(id)?;
        let _lock = self.locks.lock(id);
        let Some(mut chat) = read_chat(&file)? else {
            return Ok(None);
        };
        if !change(&mut chat) {
            return Ok(Some(chat));
        }
        chat.set_updated_at(&now_iso());
        write_atomic(&file, chat.to_json_string().as_bytes())?;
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
        if pinned {
            chat.set("pinned", true);
        } else {
            chat.remove("pinned");
        }
        write_atomic(&file, chat.to_json_string().as_bytes())?;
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
        match fs::remove_file(&file) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(ChatError::io("delete", &file, e)),
        }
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

    /// Every readable chat. Damaged or unreadable files, and files whose inner id does not
    /// match their name, are skipped rather than breaking the whole list.
    fn read_all(&self) -> Result<Vec<Chat>> {
        let mut chats = Vec::new();
        for id in self.all_ids()? {
            if let Ok(Some(chat)) = read_chat(&self.file(&id)?)
                && chat.id() == id
            {
                chats.push(chat);
            }
        }
        Ok(chats)
    }

    /// Every chat, newest first by `updatedAt`.
    pub fn list(&self) -> Result<Vec<ChatSummary>> {
        let mut list: Vec<ChatSummary> = self.read_all()?.iter().map(Chat::summary).collect();
        newest_first(&mut list);
        Ok(list)
    }

    /// Chats whose title or any message contains `query` (ignoring case), newest first.
    /// A message match carries a snippet from the first message that matches. An empty query
    /// gives the plain list.
    pub fn search(&self, query: &str) -> Result<Vec<ChatSummary>> {
        let q = js_trim(query).to_lowercase();
        if q.is_empty() {
            return self.list();
        }
        let mut results = Vec::new();
        for chat in self.read_all()? {
            let in_title = chat.title().to_lowercase().contains(&q);
            let snippet = chat
                .messages()
                .iter()
                .find_map(|m| snippet(m.content(), &q));
            if in_title || snippet.is_some() {
                results.push(ChatSummary {
                    snippet,
                    ..chat.summary()
                });
            }
        }
        newest_first(&mut results);
        Ok(results)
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
            match Chat::parse(&String::from_utf8_lossy(&bytes)) {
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
                write_atomic(&target, &bytes)?;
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
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        false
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
    Chat::parse(&String::from_utf8_lossy(&bytes))
        .map(Some)
        .map_err(|reason| ChatError::Damaged {
            path: path.to_owned(),
            reason,
        })
}

/// Writes `bytes` to a temporary file beside `path`, then renames it over `path`, so a crash
/// never leaves half a chat on disk. Windows can briefly lock a file (antivirus, the search
/// indexer), so the rename is retried a few times, as LOCAL does.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path
        .file_name()
        .map_or_else(Default::default, |n| n.to_string_lossy().into_owned());
    let tmp = path.with_file_name(format!("{name}.{:08x}.tmp", random_u64() as u32));
    if let Err(e) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(ChatError::io("save", path, e));
    }
    let mut attempt = 0;
    loop {
        match fs::rename(&tmp, path) {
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
