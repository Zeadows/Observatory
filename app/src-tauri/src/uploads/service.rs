//! Attachments: LOCAL's upload routes (`server/routes/uploads.js`), its file reading
//! (`server/files/read.js`) and how attachments become model input (`server/files/attach.js`),
//! over [`observatory_chats::UploadStore`]. Independent of Tauri; [`crate::uploads::bridge`]
//! wraps it in commands and [`crate::chat::service`] uses it when sending.
//!
//! One difference from LOCAL: a PDF's text is extracted in the page (pdf.js in its own Web
//! Worker, see `app/ui/js/chat/pdftext.js`) and arrives with the upload, because Observatory has
//! no Node. The bytes still decide what the file is: text sent with a file that is not a PDF is
//! ignored, and a PDF without text is refused. The text is stored exactly where LOCAL stores
//! it (`text`, `truncated`, `pages` in the upload's description).
//! The webview contract is the 2d-2 section of
//! `docs/architecture/2026-12-09-phase2c-chat-contract.md`.

use crate::chat::service::{check_text, js_is_blank, js_len};
use observatory_chats::{
    Chat, Format, MAX_ATTACHMENTS_PER_MESSAGE, MAX_UPLOAD_BYTES, NewUpload, Upload, UploadStore,
    base64, decode_text, detect_format, image_size, is_upload_id, limit_text,
};
use observatory_ollama::HistoryMessage;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

pub const INVALID_ID: &str = "Invalid attachment id";
pub const NOT_FOUND: &str = "Attachment not found";
pub const NOT_BASE64: &str = "File data must be base64";
pub const EMPTY_FILE: &str = "That file is empty.";
pub const NO_TEXT: &str = "That file has no text in it.";
pub const UNSUPPORTED: &str =
    "This kind of file can't be read here. PDFs, images, and text or code files work.";
pub const SCANNED_PDF: &str = "This PDF has no text to read. It is probably scanned pages \
     (pictures of text). Try a screenshot of the page instead.";
/// Observatory's own: the page did not send the PDF's text (it reads PDFs before uploading).
pub const PDF_NOT_READ: &str = "This PDF could not be read.";
pub const ONLY_IMAGES: &str = "Only images can be shown";
pub const PART_OF_MESSAGE: &str =
    "This file is part of a sent message. Delete the chat to remove it.";
pub const MISSING: &str = "An attached file is missing. Remove it and attach it again.";
pub const ALREADY_SENT: &str = "That file was already sent. Attach it again to send it once more.";

/// LOCAL's 413 wording.
pub fn too_big() -> String {
    format!(
        "That file is too big (the limit is {} MiB).",
        MAX_UPLOAD_BYTES / 1024 / 1024
    )
}

/// A PDF's text as the page read it, following LOCAL's `pdf-worker.js` output.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PdfText {
    pub text: String,
    pub pages: u64,
    #[serde(default)]
    pub truncated: bool,
}

/// The first and last `UTF-16` units of `s`, as JavaScript's `slice` would cut them.
fn js_slice(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// LOCAL's `cleanFileName`: only the last part of any path, no control characters, trimmed,
/// at most 120 characters (the first 80, `…`, the last 30), `file` when nothing is left.
pub fn clean_file_name(value: &str) -> Result<String, String> {
    check_text(value, "File name", 1000, false)?;
    let base = value.rsplit(['\\', '/']).next().unwrap_or_default();
    let base: String = base
        .chars()
        .filter(|c| !matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'))
        .collect();
    let base = base.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    let name = if js_len(base) > 120 {
        let units: Vec<u16> = base.encode_utf16().collect();
        format!(
            "{}…{}",
            js_slice(&units[..80]),
            js_slice(&units[units.len() - 30..])
        )
    } else {
        base.to_owned()
    };
    Ok(if name.is_empty() {
        "file".to_owned()
    } else {
        name
    })
}

/// Whether extracted PDF text has words, not only LOCAL's `--- Page n ---` markers.
fn has_words(text: &str) -> bool {
    text.lines().any(|line| {
        let marker = line
            .strip_prefix("--- Page ")
            .and_then(|r| r.strip_suffix(" ---"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        !marker && !js_is_blank(line)
    })
}

/// The most pixels an attached picture may have (about 40 megapixels).
pub const MAX_IMAGE_PIXELS: u64 = 40_000_000;
pub const IMAGE_TOO_LARGE: &str =
    "That picture is too large (over 40 megapixels). Make it smaller and attach it again.";
pub const IMAGE_UNREADABLE: &str = "That picture’s size can’t be read from its header, so it can’t be checked. Save it again as PNG or JPEG and attach it again.";

/// A PNG or JPEG whose size can be read and is at most [`MAX_IMAGE_PIXELS`]: its
/// `(width, height)`, or why it is refused. Review 07 G2: a picture whose header can't be read
/// is refused too (it used to pass with no limit), because a decoder may still open it.
pub fn check_image(bytes: &[u8], format: Format) -> Result<(u64, u64), &'static str> {
    let (w, h) = image_size(bytes, format).ok_or(IMAGE_UNREADABLE)?;
    if w.saturating_mul(h) > MAX_IMAGE_PIXELS {
        return Err(IMAGE_TOO_LARGE);
    }
    Ok((w, h))
}

/// LOCAL's `readAttachment`: what a file is (from its bytes) and what the model is given.
/// The returned upload has no name or bytes yet.
pub fn read_attachment(bytes: &[u8], pdf: Option<PdfText>) -> Result<NewUpload, String> {
    if bytes.is_empty() {
        return Err(EMPTY_FILE.to_owned());
    }
    match detect_format(bytes) {
        Some(Format::Pdf) => {
            let pdf = pdf.ok_or_else(|| PDF_NOT_READ.to_owned())?;
            let (text, cut) = limit_text(pdf.text);
            if !has_words(&text) {
                return Err(SCANNED_PDF.to_owned());
            }
            Ok(NewUpload {
                format: Some(Format::Pdf),
                text,
                truncated: pdf.truncated || cut,
                pages: Some(pdf.pages),
                ..NewUpload::default()
            })
        }
        Some(format @ (Format::Png | Format::Jpeg)) => {
            // Security review 2026-12-09: a small file can claim a huge picture, which the
            // page (or the model) would then try to decode.
            let (width, height) = check_image(bytes, format)?;
            Ok(NewUpload {
                format: Some(format),
                width: Some(width),
                height: Some(height),
                ..NewUpload::default()
            })
        }
        _ => {
            let decoded = decode_text(bytes).ok_or_else(|| UNSUPPORTED.to_owned())?;
            if js_is_blank(&decoded) {
                return Err(NO_TEXT.to_owned());
            }
            let (text, truncated) = limit_text(decoded);
            Ok(NewUpload {
                format: Some(Format::Text),
                text,
                truncated,
                ..NewUpload::default()
            })
        }
    }
}

fn store_error(e: observatory_chats::ChatError) -> String {
    e.to_string()
}

fn upload_id(id: &str) -> Result<&str, String> {
    if is_upload_id(id) {
        Ok(id)
    } else {
        Err(INVALID_ID.to_owned())
    }
}

fn found(store: &UploadStore, id: &str) -> Result<Upload, String> {
    store
        .get(upload_id(id)?)
        .map_err(store_error)?
        .ok_or_else(|| NOT_FOUND.to_owned())
}

fn public(upload: &Upload) -> Value {
    observatory_chats::JsonValue::Object(upload.public_meta()).to_serde_json()
}

/// `POST /api/uploads {name, data}`: reads and keeps a file. Returns `{ attachment }`.
pub fn add(
    store: &UploadStore,
    name: &str,
    data: &str,
    pdf: Option<PdfText>,
) -> Result<Value, String> {
    let name = clean_file_name(name)?;
    if !base64::is_base64_text(data) {
        return Err(NOT_BASE64.to_owned());
    }
    // Refused before decoding, so an over-large file is never held twice.
    if base64::decoded_len(data) > MAX_UPLOAD_BYTES {
        return Err(too_big());
    }
    let bytes = base64::decode(data).ok_or_else(|| NOT_BASE64.to_owned())?;
    let mut upload = read_attachment(&bytes, pdf)?;
    upload.name = name;
    upload.bytes = bytes;
    let saved = store.save(upload).map_err(store_error)?;
    Ok(json!({ "attachment": public(&saved) }))
}

/// `GET /api/uploads/text?id=`: `{ attachment, text }`, the text the model is given.
pub fn text(store: &UploadStore, id: &str) -> Result<Value, String> {
    let upload = found(store, id)?;
    Ok(json!({ "attachment": public(&upload), "text": upload.text() }))
}

/// `GET /api/uploads/file?id=`: an attached image's bytes and type, for thumbnails.
pub fn image(store: &UploadStore, id: &str) -> Result<(Vec<u8>, String), String> {
    let upload = found(store, id)?;
    if upload.kind() != "image" {
        return Err(ONLY_IMAGES.to_owned());
    }
    let bytes = store.read_bytes(&upload).map_err(store_error)?;
    // An imported picture never went through `read_attachment`: check it before the page
    // decodes it for a thumbnail (review 07 G2).
    let format = detect_format(&bytes)
        .filter(|f| matches!(f, Format::Png | Format::Jpeg))
        .ok_or(IMAGE_UNREADABLE)?;
    check_image(&bytes, format)?;
    Ok((bytes, upload.mime().to_owned()))
}

/// `POST /api/uploads/delete {id}`: removes an attachment that has not been sent.
pub fn delete(store: &UploadStore, id: &str) -> Result<bool, String> {
    let upload = found(store, id)?;
    if upload.chat_id().is_some() {
        return Err(PART_OF_MESSAGE.to_owned());
    }
    store.delete(upload.id()).map_err(store_error)
}

/// LOCAL's `resolveNewAttachments`: checks the ids sent with a new message (at most eight,
/// each an unsent upload; repeats are dropped) and returns them in order.
pub fn resolve_new(store: &UploadStore, ids: &[String]) -> Result<Vec<Upload>, String> {
    if ids.len() > MAX_ATTACHMENTS_PER_MESSAGE {
        return Err(format!(
            "Up to {MAX_ATTACHMENTS_PER_MESSAGE} files per message"
        ));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in ids {
        upload_id(id)?;
        if !seen.insert(id.as_str()) {
            continue;
        }
        let upload = store
            .get(id)
            .map_err(store_error)?
            .ok_or_else(|| MISSING.to_owned())?;
        if upload.chat_id().is_some() {
            return Err(ALREADY_SENT.to_owned());
        }
        out.push(upload);
    }
    Ok(out)
}

/// LOCAL's `quoteName`.
fn quote_name(name: &str) -> String {
    name.replace('"', "'")
}

/// LOCAL's `fileBlock`: a text file's or PDF's text, wrapped for the model.
pub fn file_block(upload: &Upload) -> String {
    let mut attrs = vec![format!("name=\"{}\"", quote_name(upload.name()))];
    if upload.kind() == "pdf"
        && let Some(pages) = upload.pages().filter(|&p| p > 0)
    {
        attrs.push(format!("pages=\"{pages}\""));
    }
    if upload.truncated() {
        attrs.push("note=\"only the first part is included\"".to_owned());
    }
    format!(
        "<attached_file {}>\n{}\n</attached_file>",
        attrs.join(" "),
        upload.text()
    )
}

fn attachment_field<'a>(a: &'a observatory_chats::JsonValue, key: &str) -> Option<&'a str> {
    a.as_object()
        .and_then(|o| o.get(key))
        .and_then(observatory_chats::JsonValue::as_str)
}

/// The conversation as sent to Ollama: LOCAL's `expandHistory`. Every message in order (the
/// request builder keeps user turns and non-empty assistant turns, and never re-sends
/// reasoning). A user message's attachments go in front of its text: text files and PDFs as
/// [`file_block`]s, images as base64 in `images` when the model can see, otherwise a note.
/// An attachment that cannot be found or read (a chat imported without its files) is named
/// in LOCAL's "no longer on this PC" note.
pub fn expand_history(store: &UploadStore, chat: &Chat, vision: bool) -> Vec<HistoryMessage> {
    chat.messages()
        .iter()
        .map(|m| {
            let mut content = crate::chat::service::workflow_text(m)
                .unwrap_or_else(|| m.content().to_owned());
            let mut images = Vec::new();
            if m.role() == "user" && !m.attachments().is_empty() {
                let mut blocks = Vec::new();
                for a in m.attachments() {
                    let name = attachment_field(a, "name").unwrap_or("file");
                    let upload = attachment_field(a, "id")
                        .and_then(|id| store.get(id).ok().flatten());
                    let Some(upload) = upload else {
                        blocks.push(format!(
                            "[An attached file, \"{}\", is no longer on this PC.]",
                            quote_name(name)
                        ));
                        continue;
                    };
                    if upload.kind() == "image" {
                        if !vision {
                            blocks.push(format!(
                                "[The user attached an image, \"{}\", but this model can't see images.]",
                                quote_name(upload.name())
                            ));
                        } else if let Ok(bytes) = store.read_bytes(&upload) {
                            // Review 07 G2: an imported picture that fails the size check is
                            // not handed to the model's decoder either.
                            let checked = detect_format(&bytes)
                                .filter(|f| matches!(f, Format::Png | Format::Jpeg))
                                .ok_or(IMAGE_UNREADABLE)
                                .and_then(|f| check_image(&bytes, f));
                            match checked {
                                Ok(_) => images.push(base64::encode(&bytes)),
                                Err(why) => blocks.push(format!(
                                    "[An attached image, \"{}\", was not sent: {why}]",
                                    quote_name(upload.name())
                                )),
                            }
                        } else {
                            blocks.push(format!(
                                "[An attached file, \"{}\", is no longer on this PC.]",
                                quote_name(name)
                            ));
                        }
                    } else {
                        blocks.push(file_block(&upload));
                    }
                }
                blocks.push(content);
                content = blocks
                    .into_iter()
                    .filter(|s| !js_is_blank(s))
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if content.is_empty() {
                    content = "(see the attached image)".to_owned();
                }
            }
            HistoryMessage {
                role: m.role().to_owned(),
                content,
                images,
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
