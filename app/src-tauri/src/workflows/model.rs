//! A workflow as a document: boxes, wires, groups and how the canvas was left. One JSON format on
//! disk, in an export and in an import. Nothing here runs anything.
//!
//! [`Workflow::check`] is the only way in. It refuses a file that is too big, too deep, has odd
//! numbers or ids, or wires that join nothing. It does not ask whether the graph makes sense: a
//! half-finished one can be saved, and `graph.rs` checks it when it runs.

use observatory_chats::{new_chat_id, now_iso};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;

pub const FORMAT: &str = "observatory-workflow";
pub const VERSION: u64 = 1;

pub const MAX_BYTES: u64 = 5 * 1024 * 1024;
pub const MAX_BOXES: usize = 2_000;
pub const MAX_WIRES: usize = 8_000;
pub const MAX_GROUPS: usize = 500;
/// Characters in one text setting.
pub const MAX_TEXT: usize = 200_000;
const MAX_DEPTH: usize = 8;
const MAX_SETTINGS: usize = 100;
const MAX_ID: usize = 40;
const MAX_SOCKET_ID: usize = 120;
pub const MAX_NAME: usize = 80;
const MAX_TITLE: usize = 200;
const MAX_DESCRIPTION: usize = 2_000;
/// How far from the middle of the canvas anything may be.
const MAX_PLACE: f64 = 1_000_000.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workflow {
    pub format: String,
    pub version: u64,
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub boxes: Vec<Node>,
    #[serde(default)]
    pub wires: Vec<Wire>,
    #[serde(default)]
    pub points: Vec<Point>,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub view: View,
}

/// One box.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub w: f64,
    #[serde(default)]
    pub h: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
    #[serde(default)]
    pub settings: Map<String, Value>,
}

/// From an output to an input, each as box id and socket id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wire {
    pub id: String,
    pub from: (String, String),
    pub to: (String, String),
    /// The last bend on the way to the input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<String>,
}

/// A bend in a wire. `parent` is the bend before it, towards the output.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub id: String,
    pub x: f64,
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub color: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
    pub snap: bool,
    pub minimap: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
            snap: false,
            minimap: true,
        }
    }
}

/// Why a file was not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Made by a newer version. The name, to show it.
    Newer(String),
    Bad(String),
}

impl Refusal {
    pub fn text(&self) -> String {
        match self {
            Self::Newer(name) => format!(
                "“{name}” was made by a newer version of Observatory, so it can’t be opened here."
            ),
            Self::Bad(why) => why.clone(),
        }
    }
}

fn bad(why: impl Into<String>) -> Refusal {
    Refusal::Bad(why.into())
}

/// A name of one line.
pub fn check_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the workflow a name.".to_owned());
    }
    if name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(format!(
            "A workflow name is one line of at most {MAX_NAME} characters."
        ));
    }
    Ok(name.to_owned())
}

/// An id: short, plain, and nothing a path or a page could misread.
fn plain_id(id: &str) -> bool {
    (1..=MAX_ID).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn one_line(text: &str, max: usize) -> bool {
    text.chars().count() <= max && !text.chars().any(char::is_control)
}

fn color_ok(color: &str) -> bool {
    color.len() <= 20
        && color
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn place_ok(numbers: &[f64]) -> bool {
    numbers
        .iter()
        .all(|n| n.is_finite() && n.abs() <= MAX_PLACE)
}

fn setting_ok(value: &Value, depth: usize) -> Result<(), &'static str> {
    if depth > MAX_DEPTH {
        return Err("is nested too deeply");
    }
    match value {
        Value::String(s) if s.chars().count() > MAX_TEXT => Err("has too much text in it"),
        Value::Array(list) => list.iter().try_for_each(|v| setting_ok(v, depth + 1)),
        Value::Object(map) => map.values().try_for_each(|v| setting_ok(v, depth + 1)),
        _ => Ok(()),
    }
}

impl Workflow {
    pub fn new(name: &str) -> Self {
        let now = now_iso();
        Self {
            format: FORMAT.to_owned(),
            version: VERSION,
            id: new_chat_id(),
            name: name.to_owned(),
            description: String::new(),
            created_at: now.clone(),
            updated_at: now,
            boxes: Vec::new(),
            wires: Vec::new(),
            points: Vec::new(),
            groups: Vec::new(),
            view: View::default(),
        }
    }

    /// Reads and checks a file's bytes.
    pub fn parse(bytes: &[u8]) -> Result<Self, Refusal> {
        if bytes.len() as u64 > MAX_BYTES {
            return Err(bad("This workflow file is too big (the limit is 5 MB)."));
        }
        // serde_json stops at 128 levels of nesting by itself.
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|_| bad("This file is not a workflow: it could not be read as JSON."))?;
        Self::from_value(value)
    }

    pub fn from_value(value: Value) -> Result<Self, Refusal> {
        if value["format"] != FORMAT {
            return Err(bad("This file is not an Observatory workflow."));
        }
        match value["version"].as_u64() {
            Some(v) if v > VERSION => {
                let name = value["name"].as_str().unwrap_or("A workflow");
                return Err(Refusal::Newer(name.chars().take(MAX_NAME).collect()));
            }
            Some(VERSION) => {}
            _ => return Err(bad("This workflow file has no version that is known here.")),
        }
        let workflow: Self = serde_json::from_value(value)
            .map_err(|e| bad(format!("This workflow file is damaged ({e}).")))?;
        workflow.check().map_err(Refusal::Bad)?;
        Ok(workflow)
    }

    /// Whether the document is one this version may keep (see the module notes).
    pub fn check(&self) -> Result<(), String> {
        check_name(&self.name)?;
        if self.description.chars().count() > MAX_DESCRIPTION {
            return Err(format!(
                "A workflow’s description is at most {MAX_DESCRIPTION} characters."
            ));
        }
        for (what, count, max) in [
            ("boxes", self.boxes.len(), MAX_BOXES),
            ("wires", self.wires.len(), MAX_WIRES),
            ("bends in its wires", self.points.len(), MAX_WIRES),
            ("groups", self.groups.len(), MAX_GROUPS),
        ] {
            if count > max {
                return Err(format!(
                    "This workflow has too many {what} ({count}; the limit is {max})."
                ));
            }
        }
        let mut boxes = HashSet::new();
        for b in &self.boxes {
            if !plain_id(&b.id) || !boxes.insert(b.id.as_str()) {
                return Err("Two boxes share an id, or an id is not a plain one.".to_owned());
            }
            if !plain_id(&b.kind) || !one_line(&b.title, MAX_TITLE) || !color_ok(&b.color) {
                return Err(format!("The box “{}” is not described properly.", b.id));
            }
            if !place_ok(&[b.x, b.y, b.w, b.h]) {
                return Err(format!("The box “{}” is nowhere on the canvas.", b.id));
            }
            if b.settings.len() > MAX_SETTINGS {
                return Err(format!("The box “{}” has too many settings.", b.id));
            }
            for (key, value) in &b.settings {
                setting_ok(value, 1)
                    .map_err(|why| format!("The setting “{key}” of the box “{}” {why}.", b.id))?;
            }
        }
        let mut points = HashSet::new();
        for p in &self.points {
            if !plain_id(&p.id) || !points.insert(p.id.as_str()) || !place_ok(&[p.x, p.y]) {
                return Err("A bend in a wire is not described properly.".to_owned());
            }
        }
        for p in &self.points {
            if p.parent.as_deref().is_some_and(|id| !points.contains(id)) {
                return Err("A bend in a wire follows one that is not there.".to_owned());
            }
        }
        self.check_bends()?;
        let mut wires = HashSet::new();
        let mut taken = HashSet::new();
        for w in &self.wires {
            if !plain_id(&w.id) || !wires.insert(w.id.as_str()) {
                return Err("Two wires share an id, or an id is not a plain one.".to_owned());
            }
            for (id, socket) in [&w.from, &w.to] {
                if !boxes.contains(id.as_str()) {
                    return Err(format!(
                        "The wire “{}” goes to a box that is not there.",
                        w.id
                    ));
                }
                if socket.is_empty() || !one_line(socket, MAX_SOCKET_ID) {
                    return Err(format!("The wire “{}” is not described properly.", w.id));
                }
            }
            if !taken.insert((w.to.0.as_str(), w.to.1.as_str())) {
                return Err("Two wires go into the same input.".to_owned());
            }
            if w.point.as_deref().is_some_and(|id| !points.contains(id)) {
                return Err("A wire goes through a bend that is not there.".to_owned());
            }
        }
        let mut groups = HashSet::new();
        for g in &self.groups {
            if !plain_id(&g.id)
                || !groups.insert(g.id.as_str())
                || !one_line(&g.title, MAX_TITLE)
                || !color_ok(&g.color)
                || !place_ok(&[g.x, g.y, g.w, g.h])
            {
                return Err("A group is not described properly.".to_owned());
            }
        }
        if !place_ok(&[self.view.x, self.view.y]) || !(0.01..=100.0).contains(&self.view.zoom) {
            return Err("The saved view is not a place on the canvas.".to_owned());
        }
        Ok(())
    }

    /// Bends follow each other in a line, never in a circle.
    fn check_bends(&self) -> Result<(), String> {
        let parents: std::collections::HashMap<&str, &str> = self
            .points
            .iter()
            .filter_map(|p| Some((p.id.as_str(), p.parent.as_deref()?)))
            .collect();
        let mut fine: HashSet<&str> = HashSet::new();
        for p in &self.points {
            let mut way = HashSet::new();
            let mut at = p.id.as_str();
            while !fine.contains(at) {
                if !way.insert(at) {
                    return Err("The bends of a wire go in a circle.".to_owned());
                }
                match parents.get(at) {
                    Some(next) => at = next,
                    None => break,
                }
            }
            fine.extend(way);
        }
        Ok(())
    }
}
