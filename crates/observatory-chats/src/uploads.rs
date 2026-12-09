//! Attached files on disk, in exactly the layout of LOCAL's `server/storage/uploads.js`, so a
//! later import from LOCAL is a plain copy:
//!
//! - `<data>/uploads/<id>.<ext>`: the file as received (`pdf`, `png`, `jpg` or `txt`);
//! - `<data>/uploads/<id>.json`: its description, written as `JSON.stringify(meta, null, 2)`:
//!   `{version: 1, id, name, kind, format, mime, size, text, truncated, pages, width, height,
//!   createdAt, chatId}`. `text` is what the model is given (a text file's text, a PDF's
//!   extracted text, empty for images). `chatId` is `null` until the message is sent.
//!
//! Ids are 24 lowercase hex characters, checked before any path is built, so a name can never
//! leave the folder. Both files are written through a temporary file and a rename. Unsent
//! uploads older than a day are removed when the store opens, as LOCAL does at start-up.
//!
//! Also here, from LOCAL's `server/files/read.js`: [`detect_format`] (from the file's own
//! bytes, never its name), [`image_size`], [`decode_text`] and [`limit_text`], and LOCAL's
//! limits from `server/config.js`.

use crate::error::{ChatError, Result};
use crate::ids::{is_valid_chat_id, new_chat_id, now_iso, parse_iso_ms};
use crate::json::{JsonObject, JsonValue};
use crate::store::write_atomic;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// LOCAL's `MAX_UPLOAD_BYTES`: 20 MB per file.
pub const MAX_UPLOAD_BYTES: usize = 20 * 1024 * 1024;
/// LOCAL's `MAX_ATTACHMENT_TEXT_CHARS`: text kept from one PDF or text file (UTF-16 units).
pub const MAX_ATTACHMENT_TEXT_CHARS: usize = 200_000;
/// LOCAL's `MAX_PDF_PAGES`.
pub const MAX_PDF_PAGES: u64 = 500;
/// LOCAL's `MAX_ATTACHMENTS_PER_MESSAGE`.
pub const MAX_ATTACHMENTS_PER_MESSAGE: usize = 8;
/// LOCAL's `PDF_TIMEOUT_MS` (the page reads PDFs in Observatory; the limit is the same).
pub const PDF_TIMEOUT_MS: u64 = 60_000;
/// LOCAL's `UNSENT_MAX_AGE_MS`: attached but never sent, removed after a day.
pub const UNSENT_MAX_AGE_MS: i64 = 24 * 60 * 60 * 1000;

/// What a file is, decided from its bytes. The names are LOCAL's `format` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Pdf,
    Png,
    Jpeg,
    Text,
}

impl Format {
    /// LOCAL's `format` value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Text => "text",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "pdf" => Self::Pdf,
            "png" => Self::Png,
            "jpeg" => Self::Jpeg,
            "text" => Self::Text,
            _ => return None,
        })
    }

    /// The data file's extension (LOCAL's `EXT`).
    fn ext(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Text => "txt",
        }
    }

    /// LOCAL's `kind`: `pdf`, `image` or `text`.
    pub fn kind(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Png | Self::Jpeg => "image",
            Self::Text => "text",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Pdf => "application/pdf",
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Text => "text/plain",
        }
    }
}

const PNG_MAGIC: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

/// LOCAL's `detectFormat`: a PDF (its `%PDF-` header at the start, or within the first KB, as
/// PDF readers allow), a PNG or a JPEG by their magic bytes, else `None` (maybe text).
pub fn detect_format(bytes: &[u8]) -> Option<Format> {
    let head = &bytes[..bytes.len().min(1024 + 4)];
    if head
        .windows(5)
        .position(|w| w == b"%PDF-")
        .is_some_and(|at| at < 1024)
    {
        return Some(Format::Pdf);
    }
    if bytes.starts_with(&PNG_MAGIC) {
        return Some(Format::Png);
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(Format::Jpeg);
    }
    None
}

fn be16(bytes: &[u8], at: usize) -> Option<u64> {
    let b = bytes.get(at..at + 2)?;
    Some(u64::from(u16::from_be_bytes([b[0], b[1]])))
}

fn be32(bytes: &[u8], at: usize) -> Option<u64> {
    let b = bytes.get(at..at + 4)?;
    Some(u64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])))
}

/// LOCAL's `imageSize`: `(width, height)` from a PNG's IHDR or a JPEG's first SOF marker, or
/// `None` when the header cannot be read. Callers refuse a picture whose size is `None`
/// (review 07 G2: fail closed).
///
/// JPEG markers may be preceded by any number of `0xFF` fill bytes, and the standalone markers
/// (TEM, RST0–7) carry no length; both are allowed, as the standard says. Anything else where a
/// marker should be, a scan or the end before a frame header, or a zero width or height reads
/// as `None`. The same rule runs in the page (`imageHeaderSize` in `ui/js/chat/attachfmt.js`).
pub fn image_size(bytes: &[u8], format: Format) -> Option<(u64, u64)> {
    let size = match format {
        Format::Png if bytes.get(12..16) == Some(b"IHDR") => (be32(bytes, 16)?, be32(bytes, 20)?),
        Format::Jpeg => {
            let mut i = 2usize;
            loop {
                if *bytes.get(i)? != 0xff {
                    return None;
                }
                while bytes.get(i) == Some(&0xff) {
                    i += 1;
                }
                let marker = *bytes.get(i)?;
                i += 1;
                if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
                    continue;
                }
                if matches!(marker, 0x00 | 0xd8 | 0xd9 | 0xda) {
                    return None;
                }
                let len = be16(bytes, i)? as usize;
                if len < 2 {
                    return None;
                }
                // SOF0..SOF15 except DHT (C4), JPG (C8) and DAC (CC).
                if (0xc0..=0xcf).contains(&marker) && ![0xc4, 0xc8, 0xcc].contains(&marker) {
                    break (be16(bytes, i + 5)?, be16(bytes, i + 3)?);
                }
                i += len;
            }
        }
        _ => return None,
    };
    (size.0 > 0 && size.1 > 0).then_some(size)
}

/// LOCAL's `decodeText`: valid UTF-8 (a byte order mark is dropped), or UTF-16 with a byte
/// order mark, with no NUL characters; line ends become `\n`. `None` for anything else.
pub fn decode_text(bytes: &[u8]) -> Option<String> {
    let utf16 = |rest: &[u8], big: bool| -> Option<String> {
        let (pairs, odd) = rest.as_chunks::<2>();
        if !odd.is_empty() {
            return None; // a fatal decoder refuses half a character
        }
        let units = pairs.iter().map(|&p| {
            if big {
                u16::from_be_bytes(p)
            } else {
                u16::from_le_bytes(p)
            }
        });
        char::decode_utf16(units)
            .collect::<std::result::Result<String, _>>()
            .ok()
    };
    let text = match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, false)?,
        [0xfe, 0xff, rest @ ..] => utf16(rest, true)?,
        _ => {
            let s = std::str::from_utf8(bytes).ok()?;
            s.strip_prefix('\u{feff}').unwrap_or(s).to_owned()
        }
    };
    if text.contains('\0') {
        return None;
    }
    Some(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// JavaScript's `s.length` (UTF-16 units).
fn js_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// LOCAL's `limitText`: at most [`MAX_ATTACHMENT_TEXT_CHARS`] UTF-16 units, and whether it
/// was cut. (Where JavaScript would cut a surrogate pair in half, the half becomes U+FFFD.)
pub fn limit_text(text: String) -> (String, bool) {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        let n = c.len_utf16();
        if units + n > MAX_ATTACHMENT_TEXT_CHARS {
            let mut out = text[..i].to_owned();
            if units < MAX_ATTACHMENT_TEXT_CHARS {
                out.push('\u{fffd}');
            }
            return (out, true);
        }
        units += n;
    }
    (text, false)
}

/// Whether `s` is an upload id (`^[a-f0-9]{24}$`). Only such ids ever become file names.
pub fn is_upload_id(s: &str) -> bool {
    is_valid_chat_id(s)
}

/// JavaScript's `Boolean(value)`.
fn truthy(v: &JsonValue) -> bool {
    match v {
        JsonValue::Null => false,
        JsonValue::Bool(b) => *b,
        JsonValue::Number(n) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        JsonValue::String(s) => !s.is_empty(),
        JsonValue::Array(_) | JsonValue::Object(_) => true,
    }
}

/// A file read and ready to keep (LOCAL's `uploads.save` arguments). `kind` and `mime` follow
/// from `format`.
#[derive(Clone, Debug, Default)]
pub struct NewUpload {
    pub name: String,
    pub format: Option<Format>,
    pub bytes: Vec<u8>,
    pub text: String,
    pub truncated: bool,
    pub pages: Option<u64>,
    pub width: Option<u64>,
    pub height: Option<u64>,
}

/// One upload's stored description. Fields this crate does not know are kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Upload {
    fields: JsonObject,
}

impl Upload {
    fn from_value(value: JsonValue) -> std::result::Result<Self, String> {
        let JsonValue::Object(fields) = value else {
            return Err("not a JSON object".to_owned());
        };
        if fields.get("id").and_then(JsonValue::as_str).is_none() {
            return Err("it has no id".to_owned());
        }
        Ok(Self { fields })
    }

    fn text_of(&self, key: &str) -> &str {
        self.fields
            .get(key)
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
    }

    pub fn id(&self) -> &str {
        self.text_of("id")
    }

    pub fn name(&self) -> &str {
        self.text_of("name")
    }

    /// `pdf`, `image` or `text`.
    pub fn kind(&self) -> &str {
        self.text_of("kind")
    }

    pub fn format(&self) -> Option<Format> {
        Format::parse(self.text_of("format"))
    }

    pub fn mime(&self) -> &str {
        self.text_of("mime")
    }

    /// What the model is given: a text file's text or a PDF's extracted text.
    pub fn text(&self) -> &str {
        self.text_of("text")
    }

    pub fn truncated(&self) -> bool {
        self.fields.get("truncated").is_some_and(truthy)
    }

    pub fn pages(&self) -> Option<u64> {
        self.fields.get("pages").and_then(JsonValue::as_u64)
    }

    pub fn created_at(&self) -> &str {
        self.text_of("createdAt")
    }

    /// The chat it was sent in, or `None` while it waits to be sent (LOCAL: falsy `chatId`).
    pub fn chat_id(&self) -> Option<&str> {
        self.fields
            .get("chatId")
            .filter(|v| truthy(v))
            .map(|v| v.as_str().unwrap_or("?"))
    }

    pub fn fields(&self) -> &JsonObject {
        &self.fields
    }

    /// LOCAL's `publicMeta`: what the page sees and a chat message stores (no text, no bytes):
    /// `{id, name, kind, mime, size, pages, chars, truncated, width, height}`.
    pub fn public_meta(&self) -> JsonObject {
        let mut o = JsonObject::new();
        // `undefined` values are left out by JSON.stringify; a stored file always has them.
        for key in ["id", "name", "kind", "mime", "size"] {
            if let Some(v) = self.fields.get(key) {
                o.insert(key, v.clone());
            }
        }
        let or_null = |key: &str| self.fields.get(key).cloned().unwrap_or_default();
        o.insert("pages", or_null("pages"));
        o.insert("chars", js_len(self.text()) as u64);
        o.insert("truncated", self.truncated());
        o.insert("width", or_null("width"));
        o.insert("height", or_null("height"));
        o
    }

    fn to_json_string(&self) -> String {
        crate::local_v1::encode_json(&JsonValue::Object(self.fields.clone()))
    }

    /// Why this description must not be saved over here (a newer format), if so.
    pub fn read_only_reason(&self) -> Option<String> {
        match crate::local_v1::check_version(
            self.fields.get("version"),
            crate::local_v1::UPLOAD_VERSION,
            "attached file's description",
        ) {
            crate::local_v1::VersionCheck::Known => None,
            crate::local_v1::VersionCheck::ReadOnly(reason) => Some(reason),
        }
    }
}

/// What [`UploadStore::mark_sent`] found.
#[derive(Clone, Debug, PartialEq)]
pub enum SentMark {
    /// Now belongs to the chat.
    Marked(Upload),
    /// No such upload.
    Missing,
    /// Already part of a message in another chat.
    AlreadySent,
}

/// The uploads folder. Safe to share between threads.
#[derive(Debug)]
pub struct UploadStore {
    dir: PathBuf,
    /// Serialises changes to descriptions (marking sent, deleting).
    lock: Mutex<()>,
}

impl UploadStore {
    /// The `uploads` folder inside `data_dir`, without touching the disk; it is created by the
    /// first save.
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        Self {
            dir: data_dir.as_ref().join("uploads"),
            lock: Mutex::new(()),
        }
    }

    /// Creates the folder if needed and removes unsent uploads older than a day (LOCAL's
    /// `init`). A failed clean-up is not an error.
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self> {
        let store = Self::new(data_dir);
        fs::create_dir_all(&store.dir)
            .map_err(|e| ChatError::io("create the uploads folder", &store.dir, e))?;
        let _ = store.clean_unsent();
        Ok(store)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn meta_file(&self, id: &str) -> Result<PathBuf> {
        if !is_upload_id(id) {
            return Err(ChatError::InvalidId(id.to_owned()));
        }
        Ok(self.dir.join(format!("{id}.json")))
    }

    fn data_file(&self, id: &str, format: Format) -> Result<PathBuf> {
        if !is_upload_id(id) {
            return Err(ChatError::InvalidId(id.to_owned()));
        }
        Ok(self.dir.join(format!("{id}.{}", format.ext())))
    }

    fn guard(&self) -> std::sync::MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps a file and its description; `chatId` starts as `null`.
    pub fn save(&self, new: NewUpload) -> Result<Upload> {
        let format = new.format.unwrap_or(Format::Text);
        fs::create_dir_all(&self.dir)
            .map_err(|e| ChatError::io("create the uploads folder", &self.dir, e))?;
        let _guard = self.guard();
        let (id, meta_path, data_path) = loop {
            let id = new_chat_id();
            let meta = self.meta_file(&id)?;
            let data = self.data_file(&id, format)?;
            // A clash is next to impossible, but never overwrite a file (LOCAL: flag 'wx').
            if !meta.exists() && !data.exists() {
                break (id, meta, data);
            }
        };
        let mut fields = JsonObject::new();
        fields.insert("version", 1u64);
        fields.insert("id", id.as_str());
        fields.insert("name", new.name);
        fields.insert("kind", format.kind());
        fields.insert("format", format.as_str());
        fields.insert("mime", format.mime());
        fields.insert("size", new.bytes.len() as u64);
        fields.insert("text", new.text);
        fields.insert("truncated", new.truncated);
        fields.insert("pages", new.pages);
        fields.insert("width", new.width);
        fields.insert("height", new.height);
        fields.insert("createdAt", now_iso());
        fields.insert("chatId", JsonValue::Null);
        let upload = Upload { fields };
        write_atomic(&data_path, &new.bytes)?;
        if let Err(e) = write_atomic(&meta_path, upload.to_json_string().as_bytes()) {
            let _ = fs::remove_file(&data_path);
            return Err(e);
        }
        Ok(upload)
    }

    /// The upload's description, or `None` (also for an id that is not an upload id). A
    /// damaged description is an error.
    pub fn get(&self, id: &str) -> Result<Option<Upload>> {
        if !is_upload_id(id) {
            return Ok(None);
        }
        let path = self.meta_file(id)?;
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(ChatError::io("read", &path, e)),
        };
        let damaged = |reason: String| ChatError::Damaged {
            path: path.clone(),
            reason,
        };
        let value = crate::local_v1::decode_json(&bytes).map_err(damaged)?;
        Upload::from_value(value).map(Some).map_err(damaged)
    }

    /// The file as received.
    pub fn read_bytes(&self, upload: &Upload) -> Result<Vec<u8>> {
        let format = upload.format().ok_or_else(|| ChatError::Damaged {
            path: self.dir.join(format!("{}.json", upload.id())),
            reason: "unknown format".to_owned(),
        })?;
        let path = self.data_file(upload.id(), format)?;
        fs::read(&path).map_err(|e| ChatError::io("read", &path, e))
    }

    /// Gives the upload to `chat_id` (LOCAL's `markSent`). Checked and written under one lock,
    /// so a file can never be sent in two chats.
    pub fn mark_sent(&self, id: &str, chat_id: &str) -> Result<SentMark> {
        let _guard = self.guard();
        let Some(mut upload) = self.get(id)? else {
            return Ok(SentMark::Missing);
        };
        match upload.chat_id() {
            Some(owner) if owner == chat_id => return Ok(SentMark::Marked(upload)),
            Some(_) => return Ok(SentMark::AlreadySent),
            None => {}
        }
        let path = self.meta_file(id)?;
        if let Some(reason) = upload.read_only_reason() {
            return Err(ChatError::ReadOnly { path, reason });
        }
        upload.fields.insert("chatId", chat_id);
        write_atomic(&self.meta_file(id)?, upload.to_json_string().as_bytes())?;
        Ok(SentMark::Marked(upload))
    }

    /// Undoes [`Self::mark_sent`] when the message could not be saved after all, so the file can
    /// be sent again. Only an upload given to `chat_id` is changed; `false` when there was
    /// nothing to undo. `chatId` goes back to `null`, as it was, so the bytes are as before.
    pub fn unmark_sent(&self, id: &str, chat_id: &str) -> Result<bool> {
        let _guard = self.guard();
        let Some(mut upload) = self.get(id)? else {
            return Ok(false);
        };
        if upload.chat_id() != Some(chat_id) {
            return Ok(false);
        }
        let path = self.meta_file(id)?;
        if let Some(reason) = upload.read_only_reason() {
            return Err(ChatError::ReadOnly { path, reason });
        }
        upload.fields.insert("chatId", JsonValue::Null);
        write_atomic(&path, upload.to_json_string().as_bytes())?;
        Ok(true)
    }

    /// Removes an upload and its file. `false` if there was none.
    pub fn delete(&self, id: &str) -> Result<bool> {
        let _guard = self.guard();
        self.delete_locked(id)
    }

    fn delete_locked(&self, id: &str) -> Result<bool> {
        let Some(upload) = self.get(id)? else {
            return Ok(false);
        };
        if let Some(format) = upload.format() {
            remove_if_there(&self.data_file(id, format)?)?;
        }
        remove_if_there(&self.meta_file(id)?)?;
        Ok(true)
    }

    /// Every readable upload; damaged descriptions are skipped.
    fn all(&self) -> Result<Vec<Upload>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(ChatError::io("list", &self.dir, e)),
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".json") else {
                continue;
            };
            if let Ok(Some(upload)) = self.get(id)
                && upload.id() == id
            {
                out.push(upload);
            }
        }
        Ok(out)
    }

    /// Removes the uploads of one chat (when the chat is deleted). Returns how many.
    pub fn delete_for_chat(&self, chat_id: &str) -> Result<usize> {
        self.delete_where(|u| u.chat_id() == Some(chat_id))
    }

    /// Removes every upload that belongs to a chat (Delete all chats).
    pub fn delete_all_sent(&self) -> Result<usize> {
        self.delete_where(|u| u.chat_id().is_some())
    }

    fn delete_where(&self, pick: impl Fn(&Upload) -> bool) -> Result<usize> {
        let _guard = self.guard();
        let mut n = 0;
        for upload in self.all()? {
            if pick(&upload) && self.delete_locked(upload.id())? {
                n += 1;
            }
        }
        Ok(n)
    }

    /// Removes uploads never sent and older than a day. Returns how many.
    pub fn clean_unsent(&self) -> Result<usize> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        self.clean_unsent_at(now)
    }

    /// [`Self::clean_unsent`] as if it were `now_ms` (milliseconds since 1970).
    pub fn clean_unsent_at(&self, now_ms: i64) -> Result<usize> {
        // An unreadable `createdAt` is NaN in LOCAL: never old enough.
        self.delete_where(|u| {
            u.chat_id().is_none()
                && parse_iso_ms(u.created_at()).is_some_and(|t| now_ms - t > UNSENT_MAX_AGE_MS)
        })
    }

    /// Moves data files that have no description (`<id>.pdf` without `<id>.json`: a save or
    /// an import cut short between its two writes) into `uploads/orphans/`. They were never
    /// usable, and nothing is deleted. Files younger than `min_age` are left alone, so a save
    /// running right now is never disturbed. Returns the names moved.
    pub fn move_orphans(&self, min_age: std::time::Duration) -> Result<Vec<String>> {
        let _guard = self.guard();
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(ChatError::io("list", &self.dir, e)),
        };
        let now = SystemTime::now();
        let mut moved = Vec::new();
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let Some((id, ext)) = name.split_once('.') else {
                continue;
            };
            if !is_upload_id(id) || !["pdf", "png", "jpg", "txt"].contains(&ext) {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let old_enough = meta
                .modified()
                .ok()
                .and_then(|m| now.duration_since(m).ok())
                .is_some_and(|age| age >= min_age);
            if !meta.is_file() || !old_enough || self.meta_file(id)?.exists() {
                continue;
            }
            let aside = self.dir.join("orphans");
            fs::create_dir_all(&aside)
                .map_err(|e| ChatError::io("create the folder for orphaned files", &aside, e))?;
            let target = crate::store::unused_name(&aside, id, ext);
            fs::rename(&path, &target).map_err(|e| ChatError::io("move aside", &path, e))?;
            moved.push(name);
        }
        moved.sort();
        Ok(moved)
    }

    // ---- S3: backup, trash and smart import ---------------------------------------------

    /// Runs `f` with the uploads folder while holding the store's lock, so no description is
    /// changed meanwhile (a backup copies files this way).
    pub fn with_lock<T>(&self, f: impl FnOnce(&Path) -> T) -> T {
        let _guard = self.guard();
        f(&self.dir)
    }

    /// Moves every upload sent in `chat_id` (data file first, then its description) into
    /// `to_dir`, under the lock. Returns the ids moved. A description is never left without
    /// its data file in the uploads folder, so a crash part way never makes an orphan here.
    pub fn take_for_chat(&self, chat_id: &str, to_dir: &Path) -> Result<Vec<String>> {
        let _guard = self.guard();
        let mut moved = Vec::new();
        for upload in self.all()? {
            if upload.chat_id() != Some(chat_id) {
                continue;
            }
            fs::create_dir_all(to_dir).map_err(|e| ChatError::io("create", to_dir, e))?;
            let id = upload.id().to_owned();
            if let Some(format) = upload.format() {
                let data = self.data_file(&id, format)?;
                if data.exists() {
                    let target = to_dir.join(data.file_name().unwrap_or_default());
                    fs::rename(&data, &target).map_err(|e| ChatError::io("move", &data, e))?;
                }
            }
            let meta = self.meta_file(&id)?;
            let target = to_dir.join(format!("{id}.json"));
            fs::rename(&meta, &target).map_err(|e| ChatError::io("move", &meta, e))?;
            moved.push(id);
        }
        moved.sort();
        Ok(moved)
    }

    /// Moves upload files back from `from_dir` (descriptions first, then data files), under the
    /// lock. A file already here with the same bytes counts as back (a restore cut short is
    /// finished); a different file with the same name refuses the whole move before anything
    /// moves ([`io::ErrorKind::AlreadyExists`]). Only upload file names are touched. Returns
    /// the ids moved back.
    pub fn put_back(&self, from_dir: &Path) -> Result<Vec<String>> {
        let _guard = self.guard();
        let names = upload_names_in(from_dir)?;
        for name in &names {
            let here = self.dir.join(name);
            if fs::symlink_metadata(&here).is_ok() && !same_bytes(&here, &from_dir.join(name)) {
                return Err(ChatError::io(
                    "restore",
                    &here,
                    io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "a different file with this name is already here",
                    ),
                ));
            }
        }
        fs::create_dir_all(&self.dir).map_err(|e| ChatError::io("create", &self.dir, e))?;
        let (metas, datas): (Vec<&String>, Vec<&String>) =
            names.iter().partition(|n| n.ends_with(".json"));
        let mut ids = Vec::new();
        for name in metas.into_iter().chain(datas) {
            let from = from_dir.join(name);
            let here = self.dir.join(name);
            if fs::symlink_metadata(&here).is_ok() {
                remove_if_there(&from)?;
            } else {
                fs::rename(&from, &here).map_err(|e| ChatError::io("restore", &here, e))?;
            }
            if let Some(id) = name.strip_suffix(".json") {
                ids.push(id.to_owned());
            }
        }
        ids.sort();
        Ok(ids)
    }

    /// Whether an upload description with this id is here.
    pub fn has(&self, id: &str) -> bool {
        self.meta_file(id).is_ok_and(|p| p.exists())
    }

    /// Total bytes in the uploads folder (for Settings > Usage).
    pub fn total_bytes(&self) -> u64 {
        fs::read_dir(&self.dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|e| e.metadata().ok())
                    .filter(fs::Metadata::is_file)
                    .map(|m| m.len())
                    .sum()
            })
            .unwrap_or(0)
    }
}

/// Upload file names (`<id>.json`, `<id>.<pdf|png|jpg|txt>`) in `dir`; nothing else.
fn upload_names_in(dir: &Path) -> Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(ChatError::io("list", dir, e)),
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| {
            n.split_once('.').is_some_and(|(id, ext)| {
                is_upload_id(id) && ["json", "pdf", "png", "jpg", "txt"].contains(&ext)
            })
        })
        .collect();
    names.sort();
    Ok(names)
}

/// Whether two files have the same bytes (`false` when either can't be read).
fn same_bytes(a: &Path, b: &Path) -> bool {
    match (fs::read(a), fs::read(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

fn remove_if_there(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(ChatError::io("delete", path, e)),
    }
}

#[path = "uploads_import.rs"]
mod import;
pub use import::{UploadCandidate, UploadImportReport};

#[cfg(test)]
#[path = "uploads_tests.rs"]
mod tests;
