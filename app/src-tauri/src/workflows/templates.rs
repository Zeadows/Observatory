//! The starter workflows. Each is an ordinary workflow file in `templates/`, checked by the tests
//! and run there from end to end against a stand-in for Ollama.

use super::catalogue;
use super::model::Workflow;
use serde_json::{Value, json};

const ALL: &[(&str, &str)] = &[
    (
        "folder-report",
        include_str!("templates/folder-report.json"),
    ),
    (
        "ask-knowledge",
        include_str!("templates/ask-knowledge.json"),
    ),
    (
        "draft-critique",
        include_str!("templates/draft-critique.json"),
    ),
    ("sort-files", include_str!("templates/sort-files.json")),
    ("fields-table", include_str!("templates/fields-table.json")),
];

pub fn get(id: &str) -> Option<Workflow> {
    let (_, text) = ALL.iter().find(|(name, _)| *name == id)?;
    Workflow::parse(text.as_bytes()).ok()
}

/// What the gallery shows: name, what it does, and the kinds of box in it.
pub fn list() -> Vec<Value> {
    ALL.iter()
        .filter_map(|(id, _)| {
            let w = get(id)?;
            let mut kinds: Vec<&str> = Vec::new();
            for b in &w.boxes {
                let title = catalogue::find(&b.kind).map_or("", |k| k.title);
                if b.kind != "note" && !kinds.contains(&title) {
                    kinds.push(title);
                }
            }
            Some(json!({
                "id": id, "name": w.name, "description": w.description, "kinds": kinds,
                "boxes": w.boxes.len(),
            }))
        })
        .collect()
}
