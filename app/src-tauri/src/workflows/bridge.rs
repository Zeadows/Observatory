//! The Workflows page's commands: thin wrappers over [`WorkflowService`], off the main thread.
//! The page never sends a path. A run's progress goes to the page as `workflow-run` events.

use super::service::{Start, WorkflowService};
use super::store::PickKind;
use super::{catalogue, model};
use crate::bridge_util::off_main;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use tauri::State;

const TASK: &str = "The workflow task failed";

pub struct WorkflowState(pub Arc<WorkflowService>);

type S<'a> = State<'a, WorkflowState>;

fn service(state: &S<'_>) -> Arc<WorkflowService> {
    Arc::clone(&state.0)
}

/// Every kind of box, and the document's limits.
#[tauri::command]
pub fn workflow_catalogue() -> Value {
    let mut all = catalogue::to_json();
    all["limits"] = serde_json::json!({
        "boxes": model::MAX_BOXES, "wires": model::MAX_WIRES, "groups": model::MAX_GROUPS,
        "text": model::MAX_TEXT, "name": model::MAX_NAME,
    });
    all
}

#[tauri::command]
pub async fn workflow_list(state: S<'_>) -> Result<Value, String> {
    off_main(service(&state), "workflow_list", TASK, |s| s.list()).await
}

#[tauri::command]
pub async fn workflow_get(state: S<'_>, id: String) -> Result<Value, String> {
    off_main(service(&state), "workflow_get", TASK, move |s| s.get(&id)).await
}

#[tauri::command]
pub async fn workflow_create(
    state: S<'_>,
    name: String,
    template: Option<String>,
) -> Result<Value, String> {
    off_main(service(&state), "workflow_create", TASK, move |s| {
        s.create(&name, template.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn workflow_save(state: S<'_>, workflow: Value) -> Result<Value, String> {
    off_main(service(&state), "workflow_save", TASK, move |s| {
        s.save(workflow)
    })
    .await
}

#[tauri::command]
pub async fn workflow_rename(state: S<'_>, id: String, name: String) -> Result<Value, String> {
    off_main(service(&state), "workflow_rename", TASK, move |s| {
        s.rename(&id, &name)
    })
    .await
}

#[tauri::command]
pub async fn workflow_duplicate(state: S<'_>, id: String) -> Result<Value, String> {
    off_main(service(&state), "workflow_duplicate", TASK, move |s| {
        s.duplicate(&id)
    })
    .await
}

#[tauri::command]
pub async fn workflow_delete(state: S<'_>, id: String) -> Result<(), String> {
    off_main(service(&state), "workflow_delete", TASK, move |s| {
        s.delete(&id)
    })
    .await
}

#[tauri::command]
pub async fn workflow_delete_all(state: S<'_>) -> Result<usize, String> {
    off_main(service(&state), "workflow_delete_all", TASK, |s| {
        s.delete_all()
    })
    .await
}

/// Asks for a file in the system dialog and adds it. Runs nothing.
#[tauri::command]
pub async fn workflow_import(state: S<'_>) -> Result<Value, String> {
    off_main(service(&state), "workflow_import", TASK, |s| s.import()).await
}

#[tauri::command]
pub async fn workflow_export(state: S<'_>, id: String) -> Result<Value, String> {
    off_main(service(&state), "workflow_export", TASK, move |s| {
        s.export(&id)
    })
    .await
}

/// Asks for a file, a folder or a place to save, for a box.
#[tauri::command]
pub async fn workflow_pick(state: S<'_>, kind: PickKind, suggest: String) -> Result<Value, String> {
    off_main(service(&state), "workflow_pick", TASK, move |s| {
        s.pick(kind, &suggest)
    })
    .await
}

#[tauri::command]
pub async fn workflow_review(state: S<'_>, id: String) -> Result<Value, String> {
    off_main(service(&state), "workflow_review", TASK, move |s| {
        s.review(&id)
    })
    .await
}

#[tauri::command]
pub async fn workflow_run(
    state: S<'_>,
    id: String,
    from: Option<String>,
    variables: HashMap<String, Value>,
    agreed: Option<BTreeSet<String>>,
) -> Result<Value, String> {
    off_main(service(&state), "workflow_run", TASK, move |s| {
        s.start(Start {
            id,
            from,
            variables,
            agreed,
        })
    })
    .await
}

#[tauri::command]
pub fn workflow_stop(state: S<'_>) -> bool {
    state.0.stop()
}

#[tauri::command]
pub fn workflow_status(state: S<'_>) -> Value {
    state.0.status()
}

/// My answer to a box that asked.
#[tauri::command]
pub fn workflow_answer(state: S<'_>, ask: String, yes: bool, text: String) -> Result<bool, String> {
    state.0.answer(&ask, yes, &text)
}

/// One run with every request it made.
#[tauri::command]
pub async fn workflow_record(state: S<'_>, workflow: String, run: String) -> Result<Value, String> {
    off_main(service(&state), "workflow_record", TASK, move |s| {
        s.record(&workflow, &run)
    })
    .await
}
