//! The Knowledge page's commands: thin wrappers over [`super::KnowledgeService`], off the main
//! thread. The page never sends a path: files and folders are chosen in the system dialog, in
//! Rust. A PDF's bytes go to the page as a raw response, for its reader.

use super::KnowledgeService;
use super::index::{Mode, Summary};
use super::store::SourceKind;
use crate::bridge_util::off_main;
use crate::chat::bridge::ChatState;
use crate::uploads::service::PdfText;
use serde_json::Value;
use std::sync::Arc;
use tauri::State;
use tauri::ipc::{Channel, Response};

const TASK: &str = "The knowledge task failed";

fn service(state: &State<'_, ChatState>) -> Arc<KnowledgeService> {
    state.service().knowledge()
}

fn events(channel: Channel<Value>) -> impl FnMut(Value) + Send {
    // A closed page is not a reason to stop: the job's result is saved.
    move |event| {
        let _ = channel.send(event);
    }
}

#[tauri::command]
pub async fn knowledge_list(state: State<'_, ChatState>) -> Result<Value, String> {
    off_main(service(&state), "knowledge_list", TASK, |s| s.list()).await
}

#[tauri::command]
pub async fn knowledge_get(state: State<'_, ChatState>, id: String) -> Result<Value, String> {
    off_main(service(&state), "knowledge_get", TASK, move |s| s.get(&id)).await
}

#[tauri::command]
pub async fn knowledge_embedding(state: State<'_, ChatState>) -> Result<Value, String> {
    off_main(service(&state), "knowledge_embedding", TASK, |s| {
        s.embedding()
    })
    .await
}

#[tauri::command]
pub async fn knowledge_create(state: State<'_, ChatState>, name: String) -> Result<Value, String> {
    off_main(service(&state), "knowledge_create", TASK, move |s| {
        s.create(&name)
    })
    .await
}

#[tauri::command]
pub async fn knowledge_rename(
    state: State<'_, ChatState>,
    id: String,
    name: String,
) -> Result<Value, String> {
    off_main(service(&state), "knowledge_rename", TASK, move |s| {
        s.rename(&id, &name)
    })
    .await
}

#[tauri::command]
pub async fn knowledge_delete(state: State<'_, ChatState>, id: String) -> Result<(), String> {
    off_main(service(&state), "knowledge_delete", TASK, move |s| {
        s.delete(&id)
    })
    .await
}

#[tauri::command]
pub async fn knowledge_delete_all(state: State<'_, ChatState>) -> Result<usize, String> {
    off_main(service(&state), "knowledge_delete_all", TASK, |s| {
        s.delete_all()
    })
    .await
}

/// `kind`: `file` (one or more) or `folder`. `null` when the dialog was cancelled.
#[tauri::command]
pub async fn knowledge_add(
    state: State<'_, ChatState>,
    id: String,
    kind: SourceKind,
    on_event: Channel<Value>,
) -> Result<Value, String> {
    off_main(service(&state), "knowledge_add", TASK, move |s| {
        s.add(&id, kind, &mut events(on_event))
    })
    .await
}

#[tauri::command]
pub async fn knowledge_remove_source(
    state: State<'_, ChatState>,
    id: String,
    source: String,
) -> Result<Value, String> {
    off_main(service(&state), "knowledge_remove_source", TASK, move |s| {
        s.remove_source(&id, &source)
    })
    .await
}

/// Indexes `source` (or every source): `all` files again, or only what is new or changed.
#[tauri::command]
pub async fn knowledge_index(
    state: State<'_, ChatState>,
    id: String,
    source: Option<String>,
    all: bool,
    on_event: Channel<Value>,
) -> Result<Summary, String> {
    let mode = if all { Mode::All } else { Mode::Changed };
    off_main(service(&state), "knowledge_index", TASK, move |s| {
        s.index(&id, source, mode, &mut events(on_event))
    })
    .await
}

#[tauri::command]
pub async fn knowledge_check(state: State<'_, ChatState>, id: String) -> Result<Value, String> {
    off_main(service(&state), "knowledge_check", TASK, move |s| {
        s.check(&id)
    })
    .await
}

#[tauri::command]
pub async fn knowledge_cancel(state: State<'_, ChatState>) -> Result<bool, String> {
    off_main(
        service(&state),
        "knowledge_cancel",
        TASK,
        |s| Ok(s.cancel()),
    )
    .await
}

/// The bytes of the PDF the running job asked the page to read (its one-time `id`).
#[tauri::command]
pub async fn knowledge_pdf_bytes(
    state: State<'_, ChatState>,
    id: String,
) -> Result<Response, String> {
    off_main(service(&state), "knowledge_pdf_bytes", TASK, move |s| {
        s.pdf_bytes(&id).map(Response::new)
    })
    .await
}

#[tauri::command]
pub async fn knowledge_pdf_text(
    state: State<'_, ChatState>,
    id: String,
    pdf: Option<PdfText>,
    error: Option<String>,
) -> Result<bool, String> {
    off_main(service(&state), "knowledge_pdf_text", TASK, move |s| {
        Ok(s.pdf_text(&id, pdf, error.as_deref()))
    })
    .await
}
