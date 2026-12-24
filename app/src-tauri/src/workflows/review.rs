//! What a workflow can do, in plain words, and whether I agreed to it.
//!
//! Each ability has a key that says exactly what it covers: this file, that folder, this model on
//! that computer. I agree to a list of keys. A run that needs a key I did not agree to asks
//! first, so changing a prompt asks nothing and choosing another folder does.
//!
//! Which computer a model is on is worked out before a run starts: a box whose model is on another
//! computer may not come after a file, a folder or a collection.

use super::boxes::{is_ai, model, reads_private};
use super::catalogue::Settings;
use super::files;
use super::graph::{LOOP, Plan, Problem, title_of};
use super::model::Workflow;
use super::run::{Env, MAX_ASKED, MAX_NEW_CHATS, MAX_WRITES};
use super::store::{Pick, Review};
use crate::remote_ollama::Destination;
use observatory_ollama::grouped;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Ability {
    pub key: String,
    /// `model`, `read`, `search`, `write`, `chat` or `loop`, for its icon.
    pub kind: &'static str,
    pub text: String,
    /// It leaves this PC or changes a file.
    pub care: bool,
}

/// Model setting → the model and the computer it means now, or why it can't be told.
pub type Models = HashMap<String, Result<(String, Destination), String>>;

/// Looks up every model the workflow's boxes name, once: the question, the check for another
/// computer and the run itself all go by the same answer.
pub fn models(workflow: &Workflow, env: &Env) -> Models {
    let mut out = Models::new();
    for b in workflow.boxes.iter().filter(|b| is_ai(&b.kind)) {
        let requested = Settings::of(b).text("model").to_owned();
        out.entry(requested)
            .or_insert_with_key(|requested| model::resolve(env, requested));
    }
    out
}

const LOOP_KEY: &str = "loop:";

/// The most times a box in a loop that asks a model or writes something may run, by the limits
/// of the loops around it. 1 when there is none.
fn most_times(plan: &Plan, order: &[usize], times: u64) -> u64 {
    order
        .iter()
        .map(|&i| {
            let node = &plan.nodes[i];
            match node.node.kind.as_str() {
                LOOP => {
                    let most = node.settings.count("most").max(1) as u64;
                    let body = plan.bodies.get(&i).map_or(&[][..], Vec::as_slice);
                    most_times(plan, body, times.saturating_mul(most))
                }
                kind if is_ai(kind) || matches!(kind, "save" | "chat") => times,
                _ => 1,
            }
        })
        .max()
        .unwrap_or(1)
}

/// Everything the workflow's boxes could do, whether or not they are wired up yet. `plan` says
/// how often, for a workflow that is wired up well enough to have one.
pub fn abilities(
    workflow: &Workflow,
    picks: &BTreeMap<String, Pick>,
    env: &Env,
    models: &Models,
    plan: Option<&Plan>,
) -> Vec<Ability> {
    let mut found: BTreeMap<String, Ability> = BTreeMap::new();
    let mut add = |a: Ability| {
        found.entry(a.key.clone()).or_insert(a);
    };
    for b in &workflow.boxes {
        let s = Settings::of(b);
        let picked = |setting: &str| {
            s.pick(setting)
                .and_then(|id| picks.get(id))
                .map(|p| p.path.clone())
        };
        match b.kind.as_str() {
            kind if is_ai(kind) => add(of_model(models, s.text("model"))),
            "file" => {
                if let Some(path) = picked("file") {
                    add(Ability {
                        key: format!("read:{path}"),
                        kind: "read",
                        text: format!("Reads the file {path}"),
                        care: false,
                    });
                }
            }
            "folder" => {
                if let Some(path) = picked("folder") {
                    let mut only = files::endings(s.text("endings"));
                    only.sort_unstable();
                    only.dedup();
                    let inside = s.on("inside");
                    let most = s.count("most");
                    let mut text = format!("Reads the text files in {path}");
                    if inside {
                        text.push_str(" and the folders in it");
                    }
                    if !only.is_empty() {
                        text.push_str(&format!(" (only {})", only.join(", ")));
                    }
                    text.push_str(&format!(", {} at most", grouped(most as u64)));
                    add(Ability {
                        key: format!(
                            "folder:{}:{}:{most}:{path}",
                            if inside { "deep" } else { "top" },
                            only.join(",")
                        ),
                        kind: "read",
                        text,
                        care: false,
                    });
                }
            }
            "save" => {
                if let Some(path) = picked("file") {
                    let how = s.text("how").to_owned();
                    let text = match how.as_str() {
                        "add" => format!("Adds to the file {path}"),
                        "number" => format!("Makes numbered copies of {path}"),
                        _ => format!("Replaces the file {path} on every run"),
                    };
                    add(Ability {
                        key: format!("write:{how}:{path}"),
                        kind: "write",
                        text,
                        care: true,
                    });
                }
            }
            "knowledge" => {
                for id in s.names("collections") {
                    let name = env
                        .knowledge
                        .store()
                        .get(&id)
                        .map_or_else(|_| "one that is gone".to_owned(), |c| c.name);
                    add(Ability {
                        key: format!("search:{id}"),
                        kind: "search",
                        text: format!("Searches your collection “{name}”"),
                        care: false,
                    });
                }
            }
            "chat" => {
                let id = s.text("chat");
                let title = env.chat.shared().0.get(id).ok().flatten();
                add(Ability {
                    key: format!("chat:{id}"),
                    kind: "chat",
                    text: match (id, title) {
                        ("", _) => "Starts a new chat with its text".to_owned(),
                        (_, Some(c)) => format!("Adds to the chat “{}”", c.title()),
                        (_, None) => "Adds to a chat that is gone".to_owned(),
                    },
                    care: false,
                });
            }
            _ => {}
        }
    }
    let times = plan.map_or(1, |plan| most_times(plan, &plan.order, 1));
    if times > 1 {
        add(Ability {
            key: format!("{LOOP_KEY}{times}"),
            kind: "loop",
            text: format!(
                "Does this in a loop, up to {} times in one run. A run stops after {MAX_ASKED} requests to models, {MAX_WRITES} files or texts written, or {MAX_NEW_CHATS} new chats",
                grouped(times)
            ),
            care: false,
        });
    }
    let mut out: Vec<Ability> = found.into_values().collect();
    out.sort_by_key(|a| (!a.care, a.kind, a.text.clone()));
    out
}

fn of_model(models: &Models, requested: &str) -> Ability {
    let default = requested.is_empty();
    match models.get(requested) {
        Some(Ok((name, to))) if to.remote => Ability {
            key: format!("model:{}@{}", if default { "" } else { name }, to.origin),
            kind: "model",
            text: format!(
                "Sends prompts to {} on another computer ({})",
                model::shown_name(name),
                to.origin
            ),
            care: true,
        },
        Some(Ok((name, to))) => {
            let on = if to.is_server() {
                "your own server on this PC"
            } else {
                "this PC"
            };
            let name = model::shown_name(name);
            Ability {
                key: format!("model:{requested}"),
                kind: "model",
                text: if default {
                    format!("Asks your default model ({name}) on {on}")
                } else {
                    format!("Asks {name} on {on}")
                },
                care: false,
            }
        }
        _ if default => Ability {
            key: "model:".to_owned(),
            kind: "model",
            text: "Asks your default model".to_owned(),
            care: false,
        },
        _ => Ability {
            key: format!("model:{requested}"),
            kind: "model",
            text: format!(
                "Asks {}, which is not available now",
                model::shown_name(requested)
            ),
            care: false,
        },
    }
}

pub fn keys(abilities: &[Ability]) -> BTreeSet<String> {
    abilities.iter().map(|a| a.key.clone()).collect()
}

/// Whether to ask before running. A yes to a loop holds for fewer times too.
pub fn must_ask(review: &Review, keys: &BTreeSet<String>) -> bool {
    let times = |key: &String| key.strip_prefix(LOOP_KEY)?.parse::<u64>().ok();
    match &review.agreed {
        Some(agreed) => {
            let most = agreed.iter().filter_map(times).max();
            !keys
                .iter()
                .all(|key| agreed.contains(key) || times(key).is_some_and(|n| most >= Some(n)))
        }
        None => review.imported || !keys.is_empty(),
    }
}

/// Refuses a run in which text from files or knowledge would reach a model on another computer.
pub fn check_remote(plan: &Plan, models: &Models) -> Result<(), Vec<Problem>> {
    let mut problems = Vec::new();
    for (i, p) in plan.nodes.iter().enumerate() {
        if !is_ai(&p.node.kind) {
            continue;
        }
        let to = models.get(p.settings.text("model"));
        if !to.is_some_and(|m| m.as_ref().is_ok_and(|(_, to)| to.remote)) {
            continue;
        }
        let mut feeding: Vec<usize> = plan
            .feeding(i)
            .into_iter()
            .filter(|f| reads_private(&plan.nodes[*f].node.kind))
            .collect();
        feeding.sort_unstable();
        if let Some(from) = feeding.first() {
            problems.push(Problem::at(
                &p.node,
                format!(
                    "{} (The text comes from “{}”.)",
                    model::REMOTE_FILES,
                    title_of(&plan.nodes[*from].node)
                ),
            ));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}
