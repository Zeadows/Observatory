//! The attachment commands: thin wrappers over [`crate::uploads::service`], mirroring LOCAL's
//! upload routes. They share the chat service's upload store, run off the main thread, and
//! reject with plain-English strings. Image bytes go back as a raw IPC response (an
//! `ArrayBuffer` in the page), never as a URL. The contract is the 2d-2 section of
//! `docs/architecture/2026-12-09-phase2c-chat-contract.md`.

use crate::bridge_util::off_main;
use crate::chat::bridge::ChatState;
use crate::uploads::service::{self as upload_service, PdfText};
use serde_json::Value;
use tauri::State;
use tauri::ipc::Response;

const TASK: &str = "The attachment task failed";

/// `POST /api/uploads {name, data}`; `pdf` is the text the page read from a PDF.
#[tauri::command]
pub async fn upload_add(
    state: State<'_, ChatState>,
    name: String,
    data: String,
    pdf: Option<PdfText>,
) -> Result<Value, String> {
    off_main(state.service(), "upload_add", TASK, move |s| {
        upload_service::add(s.uploads(), &name, &data, pdf)
    })
    .await
}

/// `GET /api/uploads/text?id=`.
#[tauri::command]
pub async fn upload_text(state: State<'_, ChatState>, id: String) -> Result<Value, String> {
    off_main(state.service(), "upload_text", TASK, move |s| {
        upload_service::text(s.uploads(), &id)
    })
    .await
}

/// `GET /api/uploads/file?id=`: the image's bytes (PNG or JPEG, checked when it was added).
#[tauri::command]
pub async fn upload_image(state: State<'_, ChatState>, id: String) -> Result<Response, String> {
    off_main(state.service(), "upload_image", TASK, move |s| {
        upload_service::image(s.uploads(), &id).map(|(bytes, _mime)| Response::new(bytes))
    })
    .await
}

/// `POST /api/uploads/delete {id}`: only for an attachment not yet sent.
#[tauri::command]
pub async fn upload_delete(state: State<'_, ChatState>, id: String) -> Result<bool, String> {
    off_main(state.service(), "upload_delete", TASK, move |s| {
        upload_service::delete(s.uploads(), &id)
    })
    .await
}
