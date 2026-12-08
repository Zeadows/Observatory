//! The attachment commands: thin wrappers over [`crate::upload_service`], mirroring LOCAL's
//! upload routes. They share the chat service's upload store, run off the main thread, and
//! reject with plain-English strings. Image bytes go back as a raw IPC response (an
//! `ArrayBuffer` in the page), never as a URL. The contract is the 2d-2 section of
//! `docs/architecture/2026-12-09-phase2c-chat-contract.md`.

use crate::applog;
use crate::chat_bridge::ChatState;
use crate::chat_service::ChatService;
use crate::upload_service::{self, PdfText};
use serde_json::Value;
use std::sync::Arc;
use tauri::State;
use tauri::ipc::Response;

/// Runs `f` on a blocking thread; an error is logged with the command's name before it goes
/// back to the page, as for the chat commands.
async fn off_main<T: Send + 'static>(
    state: &State<'_, ChatState>,
    command: &'static str,
    f: impl FnOnce(Arc<ChatService>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let service = state.service();
    let result = tauri::async_runtime::spawn_blocking(move || f(service))
        .await
        .map_err(|e| format!("The attachment task failed: {e}"))
        .and_then(|r| r);
    applog::logged(command, result)
}

/// `POST /api/uploads {name, data}`; `pdf` is the text the page read from a PDF.
#[tauri::command]
pub async fn upload_add(
    state: State<'_, ChatState>,
    name: String,
    data: String,
    pdf: Option<PdfText>,
) -> Result<Value, String> {
    off_main(&state, "upload_add", move |s| {
        upload_service::add(s.uploads(), &name, &data, pdf)
    })
    .await
}

/// `GET /api/uploads/text?id=`.
#[tauri::command]
pub async fn upload_text(state: State<'_, ChatState>, id: String) -> Result<Value, String> {
    off_main(&state, "upload_text", move |s| {
        upload_service::text(s.uploads(), &id)
    })
    .await
}

/// `GET /api/uploads/file?id=`: the image's bytes (PNG or JPEG, checked when it was added).
#[tauri::command]
pub async fn upload_image(state: State<'_, ChatState>, id: String) -> Result<Response, String> {
    off_main(&state, "upload_image", move |s| {
        upload_service::image(s.uploads(), &id).map(|(bytes, _mime)| Response::new(bytes))
    })
    .await
}

/// `POST /api/uploads/delete {id}`: only for an attachment not yet sent.
#[tauri::command]
pub async fn upload_delete(state: State<'_, ChatState>, id: String) -> Result<bool, String> {
    off_main(&state, "upload_delete", move |s| {
        upload_service::delete(s.uploads(), &id)
    })
    .await
}
