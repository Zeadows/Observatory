//! The boxes that ask a model. A prompt holds only what I typed. Everything that came through a
//! wire from a file, a document or a model goes after it, marked as data, and the prompt names
//! it as `[name]`.

use super::model::{Ask, ask as send, data_message};
use super::{Ctx, Fail, Outcome, Outputs};
use crate::workflows::catalogue::{self, Kind, slots};
use crate::workflows::value::{Val, as_text, coerce, part};
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// The value a slot names: the input, or one part of it.
pub fn slot_value(value: &Val, name: &str, path: &str) -> Result<Value, String> {
    if path.is_empty() {
        return Ok(value.v.clone());
    }
    let parsed;
    let from = match &value.v {
        // Data that came as text (a model wrote JSON).
        Value::String(s) => {
            parsed = serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
            &parsed
        }
        other => other,
    };
    part(from, path)
        .cloned()
        .ok_or_else(|| format!("“{name}” has no part called “{path}”."))
}

/// The prompt with its slots filled: typed words where they stand, the rest named and put into
/// `data`.
fn fill(ctx: &Ctx<'_>, prompt: &str, data: &mut Map<String, Value>) -> Result<String, Fail> {
    let mut out = String::new();
    let mut at = 0;
    for slot in slots(prompt) {
        let value = ctx.need(&format!("slot.{}", slot.name))?;
        let text = as_text(&slot_value(value, &slot.name, &slot.path)?);
        out.push_str(&prompt[at..slot.start]);
        if value.typed {
            out.push_str(&text);
        } else {
            let name = if slot.path.is_empty() {
                slot.name.clone()
            } else {
                format!("{}.{}", slot.name, slot.path)
            };
            out.push_str(&format!("[{name}]"));
            data.insert(name, json!(text));
        }
        at = slot.end;
    }
    out.push_str(&prompt[at..]);
    Ok(out)
}

fn all<'a>(ctx: &'a Ctx<'_>) -> Vec<&'a Val> {
    ctx.inputs.values().map(Arc::as_ref).collect()
}

/// The answer as an output: never typed, and private when anything it was made from was.
fn answer(ctx: &Ctx<'_>, v: impl Into<Value>) -> Val {
    Val::from(v, all(ctx)).written()
}

pub fn ask(ctx: &Ctx<'_>) -> Outcome {
    let s = &ctx.planned.settings;
    let mut data = Map::new();
    let prompt = fill(ctx, s.text("prompt"), &mut data)?;
    if let Some(value) = ctx.input("data") {
        data.insert("data".to_owned(), json!(value.text()));
    }
    let mut messages = vec![prompt];
    if !data.is_empty() {
        messages.push(data_message(&data));
    }
    let text = send(
        ctx,
        Ask {
            system: s.text("system").to_owned(),
            messages,
            format: None,
            parts: all(ctx),
        },
    )?;
    if text.trim().is_empty() {
        ctx.log("warn", "The model answered with nothing.");
    }
    Ok(super::outputs([("text", answer(ctx, text))]))
}

/// A request about one text, which always goes as data.
fn about_text(
    ctx: &Ctx<'_>,
    system: &str,
    prompt: String,
    format: Option<Value>,
) -> Result<String, Fail> {
    let text = ctx.need("text")?.text();
    if text.trim().is_empty() {
        return Err("The text is empty.".into());
    }
    let mut data = Map::new();
    data.insert("text".to_owned(), json!(text));
    send(
        ctx,
        Ask {
            system: system.to_owned(),
            messages: vec![prompt, data_message(&data)],
            format,
            parts: all(ctx),
        },
    )
}

pub fn summarise(ctx: &Ctx<'_>) -> Outcome {
    let s = &ctx.planned.settings;
    let length = match s.text("length") {
        "line" => "one sentence",
        "points" => "a list of at most seven short points",
        "long" => "about a page, with short headings",
        _ => "one short paragraph",
    };
    let mut prompt = format!("Summarise [text] as {length}. Keep to what it says.");
    let about = s.text("about").trim();
    if !about.is_empty() {
        prompt.push_str(&format!(" Pay attention to: {about}."));
    }
    prompt.push_str(" Reply with the summary only, in the language of the text.");
    let text = about_text(
        ctx,
        "You write short, accurate summaries in plain words.",
        prompt,
        None,
    )?;
    Ok(super::outputs([("text", answer(ctx, text.trim()))]))
}

/// The JSON object in an answer. A model that wraps it in words or a code block is forgiven.
fn object_in(text: &str) -> Option<Map<String, Value>> {
    let parse = |s: &str| match serde_json::from_str::<Value>(s) {
        Ok(Value::Object(map)) => Some(map),
        _ => None,
    };
    parse(text.trim()).or_else(|| parse(text.get(text.find('{')?..=text.rfind('}')?)?))
}

const NOT_JSON: &str =
    "The model did not answer in the form it was asked for. Try again, or choose another model.";

pub fn fields(ctx: &Ctx<'_>) -> Outcome {
    let s = &ctx.planned.settings;
    let (wanted, schema) = catalogue::fields(s.text("fields"))?;
    let names: Vec<&str> = wanted.iter().map(|(name, _)| name.as_str()).collect();
    let mut prompt = format!(
        "Fill in these fields from [text]: {}. Use only what it says. Leave a field empty when the text does not say.",
        names.join(", ")
    );
    let about = s.text("about").trim();
    if !about.is_empty() {
        prompt.push_str(&format!("\n\n{about}"));
    }
    prompt.push_str("\n\nReply as JSON.");
    let text = about_text(
        ctx,
        "You take facts out of texts and answer as JSON.",
        prompt,
        Some(schema),
    )?;
    let mut found = object_in(&text).ok_or(NOT_JSON)?;
    // Only what was asked for goes on.
    found.retain(|name, _| names.contains(&name.as_str()));
    let mut out = Outputs::new();
    for (name, kind) in &wanted {
        let value = found.entry(name.clone()).or_insert(Value::Null).clone();
        let value = match (value, kind) {
            (Value::Null, Kind::Text) => json!(""),
            (Value::Null, _) => {
                ctx.log("warn", &format!("“{name}” was not found in the text."));
                continue;
            }
            (Value::String(s), Kind::Number) => match super::logic::as_number(&s) {
                Some(n) => json!(n),
                None => {
                    ctx.log("warn", &format!("“{name}” is not a number: {s}"));
                    continue;
                }
            },
            (value, kind) => match coerce(value, *kind) {
                Ok(value) => value,
                Err(why) => {
                    ctx.log("warn", &format!("“{name}” was left out: {why}."));
                    continue;
                }
            },
        };
        out.insert(format!("field.{name}"), Arc::new(answer(ctx, value)));
    }
    out.insert(
        "data".to_owned(),
        Arc::new(answer(ctx, Value::Object(found))),
    );
    Ok(out)
}

pub fn classify(ctx: &Ctx<'_>) -> Outcome {
    let s = &ctx.planned.settings;
    let kinds = catalogue::cases(s.text("kinds"));
    const NONE: &str = "none of these";
    let mut choices: Vec<&str> = kinds.iter().map(String::as_str).collect();
    choices.push(NONE);
    let list: Vec<String> = choices.iter().map(|k| format!("- {k}")).collect();
    let mut prompt = format!(
        "Which of these kinds fits [text] best?\n{}",
        list.join("\n")
    );
    let about = s.text("about").trim();
    if !about.is_empty() {
        prompt.push_str(&format!("\n\n{about}"));
    }
    prompt.push_str("\n\nReply as JSON with the kind.");
    let schema = json!({
        "type": "object", "required": ["kind"],
        "properties": { "kind": { "type": "string", "enum": choices } },
    });
    let text = about_text(
        ctx,
        "You sort texts into kinds and answer as JSON.",
        prompt,
        Some(schema),
    )?;
    let chosen = object_in(&text)
        .and_then(|o| o.get("kind")?.as_str().map(|k| k.trim().to_lowercase()))
        .ok_or(NOT_JSON)?;
    let place = kinds.iter().position(|k| k.to_lowercase() == chosen);
    let (socket, kind) = match place {
        Some(i) => (format!("case.{i}"), kinds[i].as_str()),
        None => ("other".to_owned(), "Other"),
    };
    ctx.log("info", &format!("Sorted as {kind}."));
    let on = match ctx.input("pass") {
        Some(pass) => pass.clone(),
        None => ctx.need("text")?.clone(),
    };
    let mut out = super::outputs([("kind", answer(ctx, kind))]);
    out.insert(socket, Arc::new(on));
    Ok(out)
}
