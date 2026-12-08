//! Developer mode's settings and file picker, independent of Tauri so it can be tested.
//! Ported from LOCAL's `server/routes/developer.js`: add and remove an allowed folder, browse
//! inside the allowed folders, and attach a file from them. Everything here only reads inside
//! the allowed folders, through the same policy as the model's lookups ([`crate::dev::policy`]).
//!
//! Stricter than LOCAL (Windows has more ways to point elsewhere): browsing also hides hidden
//! and system items and cloud placeholders (the lookups refuse them anyway), and attaching
//! refuses a hard-linked file, as `read_file` does. LOCAL reads PDFs with pdf.js on the
//! server; here the page reads them ([`pdf_bytes`] hands it the bytes of a PDF inside the
//! allowed folders, and [`attach`] takes the text it read, as the upload command does).

use crate::dev::policy::{Refused, check_folder_to_allow, is_secret_name, resolve_allowed};
use crate::dev::tools::name_order;
use crate::settings::service::{body_object, only_keys, text};
use crate::uploads::service::{PdfText, read_attachment, too_big};
use observatory_chats::{
    Format, JsonValue, MAX_UPLOAD_BYTES, Settings, SettingsStore, UploadStore, detect_format,
};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// LOCAL's `MAX_FOLDERS`.
pub const MAX_FOLDERS: usize = 20;
/// Entries listed by one browse.
pub const BROWSE_MAX: usize = 1000;

fn store_error(e: observatory_chats::ChatError) -> String {
    e.to_string()
}

fn refused(r: Refused) -> String {
    r.0
}

fn io_text(e: &std::io::Error, path: &Path) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        format!("Not found: {}", path.display())
    } else {
        format!("Could not read {}: {e}", path.display())
    }
}

fn public(settings: &Settings) -> Value {
    crate::settings::service::public_with_refused(settings)
}

fn folders_value(list: &[String]) -> JsonValue {
    JsonValue::Array(list.iter().map(|f| JsonValue::from(f.as_str())).collect())
}

fn allowed(settings: &SettingsStore) -> Result<Vec<String>, String> {
    let s = settings.get().map_err(store_error)?;
    // Security review 2026-12-09: only folders that pass the rules today are browsed.
    Ok(crate::dev::policy::usable_folders(
        &crate::settings::service::stored_folders(&s),
    ))
}

/// Never shown or attached: links, hidden or system items and cloud placeholders.
fn is_private(meta: &fs::Metadata) -> bool {
    crate::win_fs::is_link(meta)
        || crate::win_fs::is_hidden_or_system(meta)
        || crate::win_fs::is_offline(meta)
}

/// LOCAL's `POST /api/dev/folders/add {path}`. Returns `{settings, added}`.
pub fn folder_add(settings: &SettingsStore, body: &Value) -> Result<Value, String> {
    let body = body_object(body)?;
    only_keys(body, &["path"])?;
    let input = body.get("path").and_then(Value::as_str).unwrap_or_default();
    let folder = check_folder_to_allow(input)?;
    let mut full = false;
    let saved = settings
        .update(|s| {
            let mut list: Vec<String> =
                s.allowed_folders().into_iter().map(str::to_owned).collect();
            if list
                .iter()
                .any(|f| f.to_lowercase() == folder.to_lowercase())
            {
                return;
            }
            if list.len() >= MAX_FOLDERS {
                full = true;
                return;
            }
            list.push(folder.clone());
            s.set("allowedFolders", folders_value(&list));
        })
        .map_err(store_error)?;
    if full {
        return Err(format!("Up to {MAX_FOLDERS} folders."));
    }
    Ok(json!({ "settings": public(&saved), "added": folder }))
}

/// LOCAL's `POST /api/dev/folders/remove {path}`. Returns `{settings}`.
pub fn folder_remove(settings: &SettingsStore, body: &Value) -> Result<Value, String> {
    let body = body_object(body)?;
    only_keys(body, &["path"])?;
    let p = body.get("path").cloned().unwrap_or(Value::Null);
    text(&p, "Folder", 1000, false)?;
    let p = p.as_str().unwrap_or_default().to_lowercase();
    let saved = settings
        .update(|s| {
            let list: Vec<String> = s
                .allowed_folders()
                .into_iter()
                .filter(|f| f.to_lowercase() != p)
                .map(str::to_owned)
                .collect();
            s.set("allowedFolders", folders_value(&list));
        })
        .map_err(store_error)?;
    Ok(json!({ "settings": public(&saved) }))
}

/// LOCAL's `GET /api/dev/browse?path=`. With no path: the allowed folders themselves.
/// Otherwise one folder inside them: `{path, parent, entries, more}`, folders first.
pub fn browse(settings: &SettingsStore, requested: Option<&str>) -> Result<Value, String> {
    let folders = allowed(settings)?;
    let Some(requested) = requested.filter(|r| !r.is_empty()) else {
        let entries: Vec<Value> = folders
            .iter()
            .map(|f| json!({ "name": f, "path": f, "type": "folder" }))
            .collect();
        return Ok(json!({ "path": null, "parent": null, "entries": entries }));
    };
    let place = resolve_allowed(&folders, requested).map_err(refused)?;
    let dir = place.abs;
    let st = fs::metadata(&dir).map_err(|e| io_text(&e, &dir))?;
    if !st.is_dir() {
        return Err("That is a file, not a folder.".to_owned());
    }
    let mut entries: Vec<(bool, String, PathBuf, Option<u64>)> = Vec::new();
    for e in fs::read_dir(&dir).map_err(|e| io_text(&e, &dir))? {
        let Ok(e) = e else { continue };
        let Ok(meta) = fs::symlink_metadata(e.path()) else {
            continue;
        };
        if is_private(&meta) {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if meta.is_dir() && !is_secret_name(&name, true) {
            entries.push((true, name, e.path(), None));
        } else if meta.is_file() && !is_secret_name(&name, false) {
            entries.push((false, name, e.path(), Some(meta.len())));
        }
    }
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| name_order(&a.1, &b.1)));
    let more = entries.len() > BROWSE_MAX;
    let list: Vec<Value> = entries
        .into_iter()
        .take(BROWSE_MAX)
        .map(|(is_dir, name, path, size)| {
            let path = path.display().to_string();
            if is_dir {
                json!({ "name": name, "path": path, "type": "folder" })
            } else {
                json!({ "name": name, "path": path, "type": "file", "size": size })
            }
        })
        .collect();
    let dir_text = dir.display().to_string();
    let root_text = place.root.display().to_string();
    let parent = if dir_text.to_lowercase() == root_text.to_lowercase() {
        None
    } else {
        dir.parent().map(|p| p.display().to_string())
    };
    Ok(json!({ "path": dir_text, "parent": parent, "entries": list, "more": more }))
}

/// A file inside the allowed folders that may be attached: a plain file with one name, within
/// the upload limit. Returns its path and bytes.
fn read_allowed_file(folders: &[String], requested: &Value) -> Result<(PathBuf, Vec<u8>), String> {
    text(requested, "Path", 1000, false)?;
    let abs = resolve_allowed(folders, requested.as_str().unwrap_or_default())
        .map_err(refused)?
        .abs;
    let st = fs::symlink_metadata(&abs).map_err(|e| io_text(&e, &abs))?;
    if !st.is_file() || is_private(&st) {
        return Err("That is not a file.".to_owned());
    }
    if st.len() > MAX_UPLOAD_BYTES as u64 {
        return Err(too_big());
    }
    match crate::win_fs::hard_link_count(&abs) {
        Ok(1) => {}
        Ok(_) => {
            return Err(format!(
                "Refused: {} is a hard link (it may be a file outside the allowed folders), so it is never read.",
                abs.display()
            ));
        }
        Err(e) => return Err(io_text(&e, &abs)),
    }
    let bytes = fs::read(&abs).map_err(|e| io_text(&e, &abs))?;
    Ok((abs, bytes))
}

/// LOCAL's `POST /api/dev/attach {path}`: attaches a file from an allowed folder. For a PDF the
/// page passes the text it read from [`pdf_bytes`] as `pdf`. Returns `{attachment}`.
pub fn attach(
    settings: &SettingsStore,
    uploads: &UploadStore,
    body: &Value,
) -> Result<Value, String> {
    let body = body_object(body)?;
    only_keys(body, &["path", "pdf"])?;
    let folders = allowed(settings)?;
    let (abs, bytes) = read_allowed_file(&folders, body.get("path").unwrap_or(&Value::Null))?;
    let pdf = match body.get("pdf") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            serde_json::from_value::<PdfText>(v.clone())
                .map_err(|_| "The PDF text is not in the expected form".to_owned())?,
        ),
    };
    let mut upload = read_attachment(&bytes, pdf)?;
    upload.name = abs
        .file_name()
        .map_or_else(|| "file".to_owned(), |n| n.to_string_lossy().into_owned());
    upload.bytes = bytes;
    let saved = uploads.save(upload).map_err(store_error)?;
    Ok(json!({ "attachment": JsonValue::Object(saved.public_meta()).to_serde_json() }))
}

/// The bytes of a PDF inside the allowed folders, for the page to read its text (pdf.js runs
/// only in the page). Anything that is not a PDF is refused.
pub fn pdf_bytes(settings: &SettingsStore, path: &str) -> Result<Vec<u8>, String> {
    let folders = allowed(settings)?;
    let (_, bytes) = read_allowed_file(&folders, &Value::from(path))?;
    if detect_format(&bytes) != Some(Format::Pdf) {
        return Err("That is not a PDF.".to_owned());
    }
    Ok(bytes)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
