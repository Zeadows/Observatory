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
use super::graph::{Plan, Problem, title_of};
use super::model::Workflow;
use super::run::Env;
use super::store::{Pick, Review};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Ability {
    pub key: String,
    /// `model`, `read`, `search`, `write` or `chat`, for its icon.
    pub kind: &'static str,
    pub text: String,
    /// It leaves this PC or changes a file.
    pub care: bool,
}

/// Everything the workflow's boxes could do, whether or not they are wired up yet.
pub fn abilities(workflow: &Workflow, picks: &BTreeMap<String, Pick>, env: &Env) -> Vec<Ability> {
    let mut found: BTreeMap<String, Ability> = BTreeMap::new();
    let mut models: HashMap<String, Ability> = HashMap::new();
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
            kind if is_ai(kind) => add(models
                .entry(s.text("model").to_owned())
                .or_insert_with(|| of_model(env, s.text("model")))
                .clone()),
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
                    add(Ability {
                        key: format!("folder:{path}"),
                        kind: "read",
                        text: format!("Reads the text files in {path}"),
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
    let mut out: Vec<Ability> = found.into_values().collect();
    out.sort_by_key(|a| (!a.care, a.kind, a.text.clone()));
    out
}

fn of_model(env: &Env, requested: &str) -> Ability {
    let default = requested.is_empty();
    match model::resolve(env, requested) {
        Ok((name, to)) if to.remote => Ability {
            key: format!("model:{}@{}", if default { "" } else { &name }, to.origin),
            kind: "model",
            text: format!(
                "Sends prompts to {} on another computer ({})",
                model::shown_name(&name),
                to.origin
            ),
            care: true,
        },
        Ok((name, to)) => {
            let on = if to.is_server() {
                "your own server on this PC"
            } else {
                "this PC"
            };
            let name = model::shown_name(&name);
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
        Err(_) if default => Ability {
            key: "model:".to_owned(),
            kind: "model",
            text: "Asks your default model".to_owned(),
            care: false,
        },
        Err(_) => Ability {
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

/// Whether to ask before running.
pub fn must_ask(review: &Review, keys: &BTreeSet<String>) -> bool {
    match &review.agreed {
        Some(agreed) => !keys.is_subset(agreed),
        None => review.imported || !keys.is_empty(),
    }
}

/// Refuses a run in which text from files or knowledge would reach a model on another computer.
pub fn check_remote(plan: &Plan, env: &Env) -> Result<(), Vec<Problem>> {
    let mut remote: HashMap<String, bool> = HashMap::new();
    let mut problems = Vec::new();
    for (i, p) in plan.nodes.iter().enumerate() {
        if !is_ai(&p.node.kind) {
            continue;
        }
        let requested = p.settings.text("model");
        let away = *remote
            .entry(requested.to_owned())
            .or_insert_with(|| model::resolve(env, requested).is_ok_and(|(_, to)| to.remote));
        if !away {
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
