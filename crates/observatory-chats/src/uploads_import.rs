//! Copying attached files in from a LOCAL `uploads` folder (LOCAL's own layout, which this
//! store shares): `<id>.json` and `<id>.<pdf|png|jpg|txt>`, both copied byte for byte.
//!
//! The source is only ever read (`fs::read` opens files read-only); nothing in it is changed,
//! renamed or deleted. An upload already here is left alone, so a second import copies nothing.
//! Files never sent in a chat (`chatId: null`) are not copied: LOCAL itself removes them after
//! a day, and here they would belong to no message.

use super::{Format, UploadStore, is_upload_id};
use crate::error::{ChatError, Result};
use crate::json::JsonValue;
use crate::store::{
    CappedError, SkippedFile, check_import_folder, is_link, not_plain_file, read_capped,
    write_atomic,
};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// An upload description (`<id>.json`) is a few hundred bytes; anything over this is damaged.
const MAX_DESCRIPTION_BYTES: u64 = 1024 * 1024;

/// What [`UploadStore::import_from`] did (or, in a dry run, would do), file by file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UploadImportReport {
    /// Upload ids copied (description and file).
    pub imported: Vec<String>,
    /// Upload ids already here, left as they were.
    pub skipped_existing: Vec<String>,
    /// Upload ids never sent in a chat, not copied.
    pub skipped_unsent: Vec<String>,
    /// Descriptions that could not be read, or whose file is missing, too big or does not
    /// match them.
    pub skipped_damaged: Vec<SkippedFile>,
    /// Files that are not part of an upload (other names, temporary files).
    pub ignored: Vec<String>,
    /// Bytes of the files copied (or that would be copied), descriptions not counted.
    pub bytes: u64,
}

/// One upload found in the source, checked.
struct Found {
    id: String,
    meta: Vec<u8>,
    data_name: String,
    size: u64,
    unsent: bool,
    chat_id: Option<String>,
}

/// Reads and checks one `<id>.json` and its file. `Err` carries the plain-English reason.
fn check_one(source: &Path, id: &str) -> std::result::Result<Found, String> {
    // Security review 2026-12-09: neither file may be a link (links are never followed).
    let meta_path = source.join(format!("{id}.json"));
    if let Some(reason) = not_plain_file(&meta_path) {
        return Err(reason);
    }
    let meta = match read_capped(&meta_path, MAX_DESCRIPTION_BYTES) {
        Ok(b) => b,
        Err(CappedError::Io(e)) => return Err(format!("could not be read ({e})")),
        Err(CappedError::TooBig(_)) => return Err("its description is too big".to_owned()),
    };
    let value = crate::local_v1::decode_json(&meta).map_err(|e| format!("not valid JSON ({e})"))?;
    let upload = super::Upload::from_value(value)?;
    if upload.id() != id {
        return Err("the id inside does not match the file name".to_owned());
    }
    let format: Format = upload
        .format()
        .ok_or_else(|| "its description names no known file type".to_owned())?;
    let data_name = format!("{id}.{}", format.ext());
    let data = fs::symlink_metadata(source.join(&data_name))
        .map_err(|_| format!("its file {data_name} is missing"))?;
    if is_link(&data) {
        return Err(format!(
            "{data_name} is a link (shortcut), and links are never followed"
        ));
    }
    if !data.is_file() {
        return Err(format!("{data_name} is not a file"));
    }
    if data.len() > super::MAX_UPLOAD_BYTES as u64 {
        return Err(format!("{data_name} is over the 20 MiB limit"));
    }
    if let Some(size) = upload.fields().get("size").and_then(JsonValue::as_u64)
        && size != data.len()
    {
        return Err(format!(
            "{data_name} is {} bytes but its description says {size}",
            data.len()
        ));
    }
    Ok(Found {
        id: id.to_owned(),
        meta,
        data_name,
        size: data.len(),
        unsent: upload.chat_id().is_none(),
        chat_id: upload.chat_id().map(str::to_owned),
    })
}

/// One upload in a LOCAL `uploads` folder, checked as [`UploadStore::import_from`] checks it
/// (S3 smart import plans per chat with these).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadCandidate {
    pub id: String,
    /// The description's bytes as read.
    pub meta: Vec<u8>,
    /// `<id>.<ext>` of its data file.
    pub data_name: String,
    pub size: u64,
    /// The chat it was sent in (`None`: never sent).
    pub chat_id: Option<String>,
}

impl UploadStore {
    /// Checks upload `id` in `source` (a LOCAL `uploads` folder, only read). `Err` is the
    /// plain-English reason it can't be imported (link, too big, damaged, file missing).
    pub fn check_candidate(
        source: &Path,
        id: &str,
    ) -> std::result::Result<UploadCandidate, String> {
        if !is_upload_id(id) {
            return Err("not an upload id".to_owned());
        }
        let found = check_one(source, id)?;
        Ok(UploadCandidate {
            id: found.id,
            meta: found.meta,
            data_name: found.data_name,
            size: found.size,
            chat_id: found.chat_id,
        })
    }

    /// Copies one checked upload in (data file first, then its description), under the lock.
    /// With `as_copy = Some((new_id, chat_id))` it is stored under `new_id` and belongs to
    /// `chat_id` (the separate copy of a chat whose history diverged); otherwise byte for byte.
    /// Never overwrites: `false` when its description is already here. The data file is read
    /// with a size cap and must still have the size that was checked.
    pub fn import_candidate(
        &self,
        source: &Path,
        candidate: &UploadCandidate,
        as_copy: Option<(&str, &str)>,
    ) -> Result<bool> {
        let (id, meta) = match as_copy {
            None => (candidate.id.clone(), candidate.meta.clone()),
            Some((new_id, chat_id)) => {
                if !is_upload_id(new_id) {
                    return Err(ChatError::InvalidId(new_id.to_owned()));
                }
                let mut value =
                    crate::local_v1::decode_json(&candidate.meta).map_err(|reason| {
                        ChatError::Damaged {
                            path: source.join(format!("{}.json", candidate.id)),
                            reason,
                        }
                    })?;
                if let Some(o) = value.as_object_mut() {
                    o.insert("id", new_id);
                    o.insert("chatId", chat_id);
                }
                (
                    new_id.to_owned(),
                    crate::local_v1::encode_json(&value).into_bytes(),
                )
            }
        };
        let ext = candidate
            .data_name
            .rsplit_once('.')
            .map_or("txt", |(_, e)| e)
            .to_owned();
        fs::create_dir_all(&self.dir)
            .map_err(|e| ChatError::io("create the uploads folder", &self.dir, e))?;
        let _guard = self.guard();
        let meta_target = self.meta_file(&id)?;
        if meta_target.exists() {
            return Ok(false);
        }
        let data_path = source.join(&candidate.data_name);
        if let Some(reason) = not_plain_file(&data_path) {
            return Err(ChatError::io(
                "read",
                &data_path,
                std::io::Error::other(reason),
            ));
        }
        let data = match read_capped(&data_path, super::MAX_UPLOAD_BYTES as u64) {
            Ok(d) if d.len() as u64 == candidate.size => d,
            Ok(_) | Err(CappedError::TooBig(_)) => {
                return Err(ChatError::Damaged {
                    path: data_path,
                    reason: "its size changed after it was checked".to_owned(),
                });
            }
            Err(CappedError::Io(e)) => return Err(ChatError::io("read", &data_path, e)),
        };
        let data_target = self.dir.join(format!("{id}.{ext}"));
        write_atomic(&data_target, &data)?;
        if let Err(e) = write_atomic(&meta_target, &meta) {
            let _ = fs::remove_file(&data_target);
            return Err(e);
        }
        Ok(true)
    }

    /// Copies uploads from `source_dir` (a LOCAL `uploads` folder) into this store.
    pub fn import_from(&self, source_dir: impl AsRef<Path>) -> Result<UploadImportReport> {
        self.import_with(source_dir.as_ref(), false)
    }

    /// What [`Self::import_from`] would do, without writing anything.
    pub fn import_dry_run(&self, source_dir: impl AsRef<Path>) -> Result<UploadImportReport> {
        self.import_with(source_dir.as_ref(), true)
    }

    fn import_with(&self, source: &Path, dry_run: bool) -> Result<UploadImportReport> {
        check_import_folder(source)?;
        let entries = fs::read_dir(source)
            .map_err(|e| ChatError::io("read the folder to import from", source, e))?;
        let mut names = BTreeSet::new();
        let mut report = UploadImportReport::default();
        for entry in entries {
            let entry =
                entry.map_err(|e| ChatError::io("read the folder to import from", source, e))?;
            match entry.file_name().into_string() {
                Ok(name) => {
                    names.insert(name);
                }
                Err(name) => report.ignored.push(name.to_string_lossy().into_owned()),
            }
        }
        let ids: Vec<String> = names
            .iter()
            .filter_map(|n| n.strip_suffix(".json"))
            .filter(|id| is_upload_id(id))
            .map(str::to_owned)
            .collect();
        // Every file that belongs to an upload description (whatever its state).
        let mut claimed: BTreeSet<String> = BTreeSet::new();
        if !dry_run {
            fs::create_dir_all(&self.dir)
                .map_err(|e| ChatError::io("create the uploads folder", &self.dir, e))?;
        }
        let _guard = self.guard();
        for id in ids {
            claimed.insert(format!("{id}.json"));
            for ext in ["pdf", "png", "jpg", "txt"] {
                let name = format!("{id}.{ext}");
                if names.contains(&name) {
                    claimed.insert(name);
                }
            }
            let found = match check_one(source, &id) {
                Ok(found) => found,
                Err(reason) => {
                    report.skipped_damaged.push(SkippedFile {
                        file: format!("{id}.json"),
                        reason,
                    });
                    continue;
                }
            };
            if found.unsent {
                report.skipped_unsent.push(found.id);
                continue;
            }
            let meta_target = self.meta_file(&found.id)?;
            let data_target = self.dir.join(&found.data_name);
            // An upload is here when its description is. A data file without one was left by
            // an import or a save cut short (it was never usable), so it is written again
            // instead of blocking the import for good (review 02 D7).
            if meta_target.exists() {
                report.skipped_existing.push(found.id);
                continue;
            }
            if !dry_run {
                let data_path = source.join(&found.data_name);
                let data =
                    fs::read(&data_path).map_err(|e| ChatError::io("read", &data_path, e))?;
                write_atomic(&data_target, &data)?;
                if let Err(e) = write_atomic(&meta_target, &found.meta) {
                    let _ = fs::remove_file(&data_target);
                    return Err(e);
                }
            }
            report.bytes += found.size;
            report.imported.push(found.id);
        }
        report
            .ignored
            .extend(names.into_iter().filter(|n| !claimed.contains(n)));
        Ok(report)
    }
}
