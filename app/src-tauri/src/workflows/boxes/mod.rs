//! What each box does. A box gets its settings and what came in, and returns its outputs. An
//! output it leaves out has no value, and what follows it is skipped.
//!
//! `ai.rs`: the boxes that ask a model, through `model.rs`, which is the only place a workflow
//! talks to one. `logic.rs`: everything that only changes values. The rest is here.

pub mod ai;
pub mod logic;
pub mod model;

use super::catalogue::MODEL_OPTIONS;
use super::files;
use super::graph::Planned;
use super::live::{Live, SHOWN};
use super::review::Models;
use super::run::{Cap, Env};
use super::store::{Pick, PickKind};
use super::value::Val;
use crate::knowledge::search::Room;
use observatory_ollama::CancelToken;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Why a box ended without outputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fail {
    /// The run was stopped.
    Stopped,
    Error(String),
    /// The run reached what one run may do. It ends, also in a loop that leaves failed items out.
    Limit(String),
}

impl From<String> for Fail {
    fn from(why: String) -> Self {
        Self::Error(why)
    }
}

impl From<&str> for Fail {
    fn from(why: &str) -> Self {
        Self::Error(why.to_owned())
    }
}

pub type Outputs = HashMap<String, Arc<Val>>;
pub type Outcome = Result<Outputs, Fail>;

/// One box as it runs.
pub struct Ctx<'a> {
    pub env: &'a Env,
    pub live: &'a Live,
    pub planned: &'a Planned,
    /// Input socket → value. Inputs without a wire are not here.
    pub inputs: BTreeMap<String, Arc<Val>>,
    pub picks: &'a BTreeMap<String, Pick>,
    /// What I gave for each Variable box.
    pub variables: &'a HashMap<String, Value>,
    /// Which model each model setting meant when the run started.
    pub models: &'a Models,
}

impl Ctx<'_> {
    pub fn id(&self) -> &str {
        &self.planned.node.id
    }

    pub fn cancel(&self) -> &CancelToken {
        &self.live.cancel
    }

    pub fn input(&self, id: &str) -> Option<&Val> {
        self.inputs.get(id).map(Arc::as_ref)
    }

    pub fn need(&self, id: &str) -> Result<&Val, Fail> {
        self.input(id)
            .ok_or_else(|| Fail::Error("Something it needs did not arrive.".to_owned()))
    }

    pub fn log(&self, level: &str, text: &str) {
        self.live.log(Some(self.id()), level, text);
    }
}

pub fn outputs<const N: usize>(list: [(&str, Val); N]) -> Outputs {
    list.into_iter()
        .map(|(id, v)| (id.to_owned(), Arc::new(v)))
        .collect()
}

/// The path chosen for a setting, if it is of the right kind.
fn picked<'a>(
    planned: &Planned,
    picks: &'a BTreeMap<String, Pick>,
    setting: &str,
    kind: PickKind,
) -> Result<&'a Path, String> {
    let what = match kind {
        PickKind::File => "Choose a file for this box.",
        PickKind::Folder => "Choose a folder for this box.",
        PickKind::Save => "Choose where this box saves.",
    };
    planned
        .settings
        .pick(setting)
        .and_then(|id| picks.get(id))
        .filter(|p| p.kind == kind)
        .map(|p| Path::new(p.path.as_str()))
        .ok_or_else(|| what.to_owned())
}

/// What can be told to be wrong before anything runs.
pub fn check(planned: &Planned, picks: &BTreeMap<String, Pick>) -> Result<(), String> {
    let s = &planned.settings;
    match planned.node.kind.as_str() {
        "file" => picked(planned, picks, "file", PickKind::File).map(|_| ()),
        "folder" => picked(planned, picks, "folder", PickKind::Folder).map(|_| ()),
        "save" => {
            let path = picked(planned, picks, "file", PickKind::Save)?;
            files::check_target(path)
                .map(|_| ())
                .map_err(|e| format!("It can’t save there. {e}"))
        }
        "ask" if s.text("prompt").trim().is_empty() => Err("Write a prompt first.".to_owned()),
        "ask"
            if planned.from.contains_key("data")
                && super::catalogue::slots(s.text("prompt"))
                    .iter()
                    .any(|slot| slot.name == "data") =>
        {
            Err("The prompt names {{data}}, and the Data input has a wire too, so the model could not tell them apart. Give the one in the prompt another name.".to_owned())
        }
        "fields" => super::catalogue::fields(s.text("fields")).map(|_| ()),
        "classify" if super::catalogue::cases(s.text("kinds")).len() < 2 => {
            Err("Write at least two kinds, one on each line.".to_owned())
        }
        "switch" if super::catalogue::cases(s.text("cases")).is_empty() => {
            Err("Write at least one case.".to_owned())
        }
        "knowledge" if s.names("collections").is_empty() => {
            Err("Choose a collection to search.".to_owned())
        }
        "extract" => logic::pattern(s.text("pattern"), s.on("case")).map(|_| ()),
        "if" if s.text("test") == "matches" => {
            logic::pattern(s.text("than"), s.on("case")).map(|_| ())
        }
        "if" if matches!(s.text("test"), "more" | "less")
            && logic::as_number(s.text("than")).is_none() =>
        {
            Err("Compare with a number.".to_owned())
        }
        "json-set" if s.text("path").trim().is_empty() => {
            Err("Write which part to put the value in.".to_owned())
        }
        _ => Ok(()),
    }
}

pub fn is_ai(kind: &str) -> bool {
    matches!(kind, "ask" | "fields" | "summarise" | "classify")
}

/// Boxes whose text comes from my files.
pub fn reads_private(kind: &str) -> bool {
    matches!(kind, "file" | "folder" | "knowledge")
}

/// What a box's result depends on besides its settings and inputs, for a box whose result may be
/// used again. `None`: it runs every time. Those that only change values are not worth
/// remembering, files are read again to see whether they changed, and a question to me is a new
/// question each time. A box that writes always writes: Run means do it, and what it wrote
/// before may be gone by now.
pub fn salt(ctx: &Ctx<'_>) -> Option<String> {
    let s = &ctx.planned.settings;
    match ctx.planned.node.kind.as_str() {
        kind if is_ai(kind) => (!s.on("fresh")).then(|| model::salt(ctx).ok()).flatten(),
        "knowledge" => {
            let store = ctx.env.knowledge.store();
            let parts: Vec<Value> = s
                .names("collections")
                .iter()
                .map(|id| json!([id, store.get(id).map(|c| c.updated_at).unwrap_or_default()]))
                .collect();
            Some(
                json!([
                    parts,
                    ctx.env
                        .settings
                        .get()
                        .ok()
                        .map(|s| { crate::retrieval::embedding_setting(&s).to_owned() })
                ])
                .to_string(),
            )
        }
        "delay" => Some(String::new()),
        _ => None,
    }
}

pub fn run(ctx: &Ctx<'_>) -> Outcome {
    let s = &ctx.planned.settings;
    match ctx.planned.node.kind.as_str() {
        "text" => Ok(outputs([("text", Val::typed(s.text("text")))])),
        "number" => Ok(outputs([("number", Val::typed(s.number("number")))])),
        "toggle" => Ok(outputs([("on", Val::typed(s.on("on")))])),
        "variable" => variable(ctx),
        "file" => file(ctx),
        "folder" => folder(ctx),
        "ask" => ai::ask(ctx),
        "fields" => ai::fields(ctx),
        "summarise" => ai::summarise(ctx),
        "classify" => ai::classify(ctx),
        "knowledge" => knowledge(ctx),
        "delay" => delay(ctx),
        "approve" => approve(ctx),
        "ask-me" => ask_me(ctx),
        "show" => show(ctx),
        "save" => save(ctx),
        "chat" => chat(ctx),
        kind => logic::run(kind, ctx),
    }
}

fn variable(ctx: &Ctx<'_>) -> Outcome {
    let s = &ctx.planned.settings;
    let given = ctx
        .variables
        .get(ctx.id())
        .cloned()
        .unwrap_or_else(|| json!(s.text("value")));
    let text = super::value::as_text(&given);
    let name = ctx.planned.title();
    let value = match s.text("kind") {
        "number" => json!(
            given
                .as_f64()
                .or_else(|| logic::as_number(&text))
                .ok_or_else(|| Fail::Error(format!("“{name}” needs a number.")))?
        ),
        "toggle" => json!(given.as_bool().unwrap_or_else(|| matches!(
            text.trim().to_lowercase().as_str(),
            "on" | "yes" | "true" | "1"
        ))),
        _ => json!(text),
    };
    Ok(outputs([("value", Val::typed(value))]))
}

// ---- files and folders -------------------------------------------------------------------

fn file(ctx: &Ctx<'_>) -> Outcome {
    let path = picked(ctx.planned, ctx.picks, "file", PickKind::File)?;
    let (name, text) = files::read_file(path, files::MAX_READ)
        .map_err(|e| format!("The file could not be read. {e}"))?;
    Ok(outputs([
        ("text", Val::private(text)),
        ("name", Val::private(name)),
    ]))
}

fn folder(ctx: &Ctx<'_>) -> Outcome {
    let s = &ctx.planned.settings;
    let path = picked(ctx.planned, ctx.picks, "folder", PickKind::Folder)?;
    let found = files::read_folder(
        path,
        s.text("endings"),
        s.on("inside"),
        s.count("most"),
        ctx.cancel(),
    )
    .map_err(|e| format!("The folder could not be read. {e}"))?;
    if ctx.cancel().is_cancelled() {
        return Err(Fail::Stopped);
    }
    if let Some(partial) = &found.partial {
        ctx.log("warn", partial);
    }
    const NAMED: usize = 20;
    for (name, why) in found.left_out.iter().take(NAMED) {
        ctx.log("warn", &format!("Left out {name}: {why}"));
    }
    if found.left_out.len() > NAMED {
        ctx.log(
            "warn",
            &format!("Left out {} more.", found.left_out.len() - NAMED),
        );
    }
    if found.files.is_empty() {
        return Err("No text files were found in that folder.".into());
    }
    let names: Vec<&String> = found.files.iter().map(|(name, _)| name).collect();
    let names = json!(names);
    let files: Vec<Value> = found
        .files
        .iter()
        .map(|(name, text)| json!({ "name": name, "text": text }))
        .collect();
    ctx.log("info", &format!("Read {} files.", files.len()));
    Ok(outputs([
        ("files", Val::private(files)),
        ("names", Val::private(names)),
    ]))
}

fn save(ctx: &Ctx<'_>) -> Outcome {
    let path = picked(ctx.planned, ctx.picks, "file", PickKind::Save)?;
    let text = ctx.need("text")?.text();
    let how = files::How::parse(ctx.planned.settings.text("how"));
    ctx.live.spent.take(Cap::Write)?;
    let name = files::write(path, &text, how).map_err(|e| format!("It was not saved. {e}"))?;
    ctx.log("info", &format!("Saved {name}."));
    ctx.live.set(
        ctx.id(),
        super::live::State::Running,
        json!({ "note": format!("Saved {name}") }),
    );
    Ok(Outputs::new())
}

// ---- knowledge ---------------------------------------------------------------------------

fn knowledge(ctx: &Ctx<'_>) -> Outcome {
    let s = &ctx.planned.settings;
    let question = ctx.need("question")?;
    let ids = crate::knowledge::service::check_ids(&s.names("collections"))?;
    let settings = ctx.env.settings.get().map_err(|e| e.to_string())?;
    let text = question.text();
    if text.trim().is_empty() {
        return Err("The question is empty.".into());
    }
    let _claim = model::wait_for_turn(ctx)?;
    // The search runs on this PC: words, and vectors from the local embedding model.
    let n = ctx.live.record(
        ctx.id(),
        json!({ "kind": "search", "question": text, "collections": ids, "remote": false }),
    );
    let found = ctx.env.knowledge.retrieve(
        &ids,
        &text,
        None,
        Room {
            chars: s.count("most"),
            per_token: 4.0,
        },
        &settings,
        ctx.cancel(),
    );
    if ctx.cancel().is_cancelled() {
        return Err(Fail::Stopped);
    }
    if let Some(note) = found.record["note"].as_str() {
        ctx.log("warn", note);
    }
    let passages = found.record["passages"].as_array().cloned();
    let passages = passages.unwrap_or_default();
    ctx.live.sent(n, json!({ "passages": passages }));
    let mut sources: Vec<String> = Vec::new();
    for p in &passages {
        let parts: Vec<&str> = ["file", "heading", "place"]
            .iter()
            .filter_map(|key| p[*key].as_str())
            .collect();
        let source = format!(
            "{} ({})",
            parts.join(", "),
            p["collection"].as_str().unwrap_or_default()
        );
        if !sources.contains(&source) {
            sources.push(source);
        }
    }
    Ok(outputs([
        (
            "passages",
            Val::private(crate::knowledge::search::message_text(&passages)),
        ),
        ("sources", Val::private(sources)),
        ("found", Val::private(!passages.is_empty())),
    ]))
}

// ---- waiting, and asking me --------------------------------------------------------------

fn delay(ctx: &Ctx<'_>) -> Outcome {
    let until = Instant::now() + Duration::from_secs_f64(ctx.planned.settings.number("seconds"));
    while Instant::now() < until {
        if ctx.cancel().is_cancelled() {
            return Err(Fail::Stopped);
        }
        let left = until.saturating_duration_since(Instant::now());
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
    Ok(outputs([("value", ctx.need("value")?.clone())]))
}

/// What a question shows of a value: enough to judge it, not megabytes.
fn shown(text: &str) -> (String, bool) {
    let short: String = text.chars().take(SHOWN).collect();
    let cut = short.len() < text.len();
    (short, cut)
}

fn approve(ctx: &Ctx<'_>) -> Outcome {
    let value = ctx.need("value")?;
    let (text, cut) = shown(&value.text());
    let answer = ctx
        .live
        .ask(
            ctx.id(),
            json!({
                "kind": "approve", "question": ctx.planned.settings.text("question"),
                "title": ctx.planned.title(), "value": text, "cut": cut,
            }),
        )
        .ok_or(Fail::Stopped)?;
    ctx.log(
        "info",
        if answer.yes {
            "You said yes."
        } else {
            "You said no."
        },
    );
    Ok(outputs([(
        if answer.yes { "yes" } else { "no" },
        value.clone(),
    )]))
}

fn ask_me(ctx: &Ctx<'_>) -> Outcome {
    let s = &ctx.planned.settings;
    let value = ctx.input("value");
    let (text, cut) = shown(&value.map(Val::text).unwrap_or_default());
    // Starting from a cut text would lose the rest of it.
    let edit = s.on("edit") && !cut;
    let answer = ctx
        .live
        .ask(
            ctx.id(),
            json!({
                "kind": "text", "question": s.text("question"), "title": ctx.planned.title(),
                "value": value.map(|_| &text), "cut": cut, "edit": edit,
            }),
        )
        .ok_or(Fail::Stopped)?;
    // What I wrote is mine. Text I started from and sent on may still hold what a file or a
    // model said, so it stays what it was.
    let out = match value {
        Some(value) if edit => Val::from(answer.text, [value]),
        _ => Val::typed(answer.text),
    };
    Ok(outputs([("text", out)]))
}

// ---- outputs -----------------------------------------------------------------------------

fn show(ctx: &Ctx<'_>) -> Outcome {
    let (text, cut) = shown(&ctx.need("value")?.text());
    ctx.live.set(
        ctx.id(),
        super::live::State::Running,
        json!({ "shown": text, "as": ctx.planned.settings.text("as"), "cut": cut }),
    );
    Ok(Outputs::new())
}

fn chat(ctx: &Ctx<'_>) -> Outcome {
    let text = ctx.need("text")?.text();
    if text.trim().is_empty() {
        return Err("There is no text to send.".into());
    }
    let to = ctx.planned.settings.text("chat");
    ctx.live.spent.take(if to.is_empty() {
        Cap::NewChat
    } else {
        Cap::Write
    })?;
    let (id, title) = ctx.env.chat.add_from_workflow(
        Some(to).filter(|c| !c.is_empty()),
        &ctx.live.name,
        &text,
    )?;
    ctx.log("info", &format!("Added to the chat “{title}”."));
    ctx.live.set(
        ctx.id(),
        super::live::State::Running,
        json!({ "note": format!("Added to “{title}”"), "chat": id }),
    );
    Ok(Outputs::new())
}

/// The box's own values for the options it has.
pub fn options(planned: &Planned) -> serde_json::Map<String, Value> {
    const WHOLE: &[&str] = &["top_k", "num_predict", "num_ctx"];
    MODEL_OPTIONS
        .iter()
        .filter_map(|id| {
            let n = planned.settings.optional(id)?;
            let n = if WHOLE.contains(id) {
                json!(n.round() as i64)
            } else {
                json!(n)
            };
            Some(((*id).to_owned(), n))
        })
        .collect()
}
