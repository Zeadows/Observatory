//! Boxes that only change values. They never wait and never touch a file or a model.

use super::ai::slot_value;
use super::{Ctx, Fail, Outcome, Outputs, outputs};
use crate::workflows::catalogue::{cases, slots};
use crate::workflows::value::{Val, as_text, part, steps};
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// Things one output list may hold.
pub const MAX_ITEMS: usize = 100_000;

pub fn run(kind: &str, ctx: &Ctx<'_>) -> Outcome {
    match kind {
        "if" => test(ctx),
        "switch" => switch(ctx),
        "merge" => merge(ctx),
        "template" => template(ctx),
        "split" => split(ctx),
        "join" => join(ctx),
        "extract" => extract(ctx),
        "json-get" => get(ctx),
        "json-set" => put(ctx),
        _ => Err("This kind of box can’t run here.".into()),
    }
}

/// A number in a text, with a comma or a point.
pub fn as_number(text: &str) -> Option<f64> {
    let text = text.trim();
    text.parse::<f64>()
        .or_else(|_| text.replace(',', ".").parse())
        .ok()
        .filter(|n| n.is_finite())
}

/// `\n` and `\t` as I write them in a one-line setting.
fn marks(text: &str) -> String {
    text.replace("\\n", "\n").replace("\\t", "\t")
}

/// A pattern. This engine takes time in proportion to the text, whatever the pattern.
pub fn pattern(text: &str, case: bool) -> Result<Regex, String> {
    if text.is_empty() {
        return Err("Write a pattern first.".to_owned());
    }
    RegexBuilder::new(text)
        .case_insensitive(!case)
        .multi_line(true)
        .size_limit(2 * 1024 * 1024)
        .build()
        .map_err(|_| "This pattern can’t be used. Check its brackets and signs.".to_owned())
}

/// What goes on: the "Send on" input when it has a wire, otherwise the value itself.
fn passed(ctx: &Ctx<'_>) -> Result<Val, Fail> {
    Ok(match ctx.input("pass") {
        Some(pass) => pass.clone(),
        None => ctx.need("value")?.clone(),
    })
}

fn test(ctx: &Ctx<'_>) -> Outcome {
    let s = &ctx.planned.settings;
    let value = ctx.need("value")?;
    let text = value.text();
    let than = s.text("than");
    let same_case = |t: &str| {
        if s.on("case") {
            t.to_owned()
        } else {
            t.to_lowercase()
        }
    };
    let compare = |more: bool| -> Result<bool, Fail> {
        let a = value
            .v
            .as_f64()
            .or_else(|| as_number(&text))
            .ok_or("The value is not a number, so it can’t be compared.")?;
        let b = as_number(than).ok_or("Compare with a number.")?;
        Ok(if more { a > b } else { a < b })
    };
    let yes = match s.text("test") {
        "equals" => same_case(text.trim()) == same_case(than.trim()),
        "contains" => same_case(&text).contains(&same_case(than)),
        "matches" => pattern(than, s.on("case"))?.is_match(&text),
        "more" => compare(true)?,
        "less" => compare(false)?,
        _ => match &value.v {
            Value::Bool(on) => *on,
            Value::Null => false,
            Value::Array(list) => !list.is_empty(),
            Value::Object(map) => !map.is_empty(),
            Value::Number(_) => true,
            Value::String(s) => !s.trim().is_empty(),
        },
    };
    Ok(outputs([(if yes { "yes" } else { "no" }, passed(ctx)?)]))
}

fn switch(ctx: &Ctx<'_>) -> Outcome {
    let text = ctx.need("value")?.text().trim().to_lowercase();
    let socket = cases(ctx.planned.settings.text("cases"))
        .iter()
        .position(|c| c.to_lowercase() == text)
        .map_or_else(|| "other".to_owned(), |i| format!("case.{i}"));
    Ok(Outputs::from([(socket, Arc::new(passed(ctx)?))]))
}

fn merge(ctx: &Ctx<'_>) -> Outcome {
    let s = &ctx.planned.settings;
    // In the order of the sockets, not of their names ("in.10" comes after "in.2").
    let arrived: Vec<&Val> = (1..=s.count("count"))
        .filter_map(|n| ctx.input(&format!("in.{n}")))
        .collect();
    let first = *arrived.first().ok_or("Nothing arrived.")?;
    let parts = arrived.iter().copied();
    let value = match s.text("take") {
        "list" => Val::from(
            arrived.iter().map(|v| v.v.clone()).collect::<Vec<Value>>(),
            parts,
        ),
        "text" => Val::from(
            arrived
                .iter()
                .map(|v| v.text())
                .collect::<Vec<_>>()
                .join("\n\n"),
            parts,
        ),
        _ => first.clone(),
    };
    Ok(outputs([("value", value)]))
}

fn template(ctx: &Ctx<'_>) -> Outcome {
    let text = ctx.planned.settings.text("text");
    let mut out = String::new();
    let mut at = 0;
    for slot in slots(text) {
        let value = ctx.need(&format!("slot.{}", slot.name))?;
        out.push_str(&text[at..slot.start]);
        out.push_str(&as_text(&slot_value(value, &slot.name, &slot.path)?));
        if out.len() > crate::workflows::value::MAX_VALUE_BYTES {
            return Err("The filled-in text is too long.".into());
        }
        at = slot.end;
    }
    out.push_str(&text[at..]);
    Ok(outputs([(
        "text",
        Val::from(out, ctx.inputs.values().map(Arc::as_ref)),
    )]))
}

fn split(ctx: &Ctx<'_>) -> Outcome {
    let s = &ctx.planned.settings;
    let value = ctx.need("text")?;
    let text = value.text();
    let mark = marks(s.text("mark"));
    let pieces: Vec<&str> = match s.text("at") {
        "mark" if mark.is_empty() => return Err("Write the text to cut at.".into()),
        "mark" => text.split(mark.as_str()).collect(),
        "paragraphs" => {
            let empty_line = Regex::new(r"\n[ \t]*\n").expect("a fixed pattern");
            empty_line.split(&text).collect()
        }
        _ => text.lines().collect(),
    };
    let list: Vec<Value> = pieces
        .into_iter()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| json!(p))
        .collect();
    if list.len() > MAX_ITEMS {
        return Err("The text has too many parts.".into());
    }
    let count = list.len();
    Ok(outputs([
        ("list", Val::from(list, [value])),
        ("count", Val::from(count, [value])),
    ]))
}

fn join(ctx: &Ctx<'_>) -> Outcome {
    let value = ctx.need("list")?;
    let list = value.v.as_array().ok_or("It did not get a list.")?;
    let text = list
        .iter()
        .map(as_text)
        .collect::<Vec<_>>()
        .join(&marks(ctx.planned.settings.text("mark")));
    Ok(outputs([("text", Val::from(text, [value]))]))
}

fn extract(ctx: &Ctx<'_>) -> Outcome {
    let s = &ctx.planned.settings;
    let value = ctx.need("text")?;
    let text = value.text();
    let found: Vec<Value> = pattern(s.text("pattern"), s.on("case"))?
        .captures_iter(&text)
        .take(MAX_ITEMS)
        .filter_map(|c| c.iter().skip(1).flatten().next().or_else(|| c.get(0)))
        .map(|m| json!(m.as_str()))
        .collect();
    let mut out = outputs([("found", Val::from(!found.is_empty(), [value]))]);
    if let Some(first) = found.first() {
        out.insert(
            "first".to_owned(),
            Arc::new(Val::from(first.clone(), [value])),
        );
    }
    out.insert("all".to_owned(), Arc::new(Val::from(found, [value])));
    Ok(out)
}

fn get(ctx: &Ctx<'_>) -> Outcome {
    let value = ctx.need("data")?;
    let parsed;
    let from = match &value.v {
        Value::String(s) => {
            parsed = serde_json::from_str::<Value>(s)
                .map_err(|_| "The text it got is not JSON, so nothing can be taken from it.")?;
            &parsed
        }
        other => other,
    };
    let found = part(from, ctx.planned.settings.text("path")).filter(|v| !v.is_null());
    let mut out = outputs([("found", Val::from(found.is_some(), [value]))]);
    if let Some(found) = found {
        out.insert(
            "value".to_owned(),
            Arc::new(Val::from(found.clone(), [value])),
        );
    }
    Ok(out)
}

fn put(ctx: &Ctx<'_>) -> Outcome {
    let value = ctx.need("value")?;
    let into = ctx.input("data");
    let mut data = into.map_or_else(|| Value::Object(Map::new()), |v| v.v.clone());
    let path = steps(ctx.planned.settings.text("path"));
    if path.is_empty() || path.len() > 32 {
        return Err("Write which part to put the value in.".into());
    }
    let mut at = &mut data;
    for (n, step) in path.iter().enumerate() {
        let last = n + 1 == path.len();
        at = match at {
            Value::Array(list) => {
                let i: usize = step
                    .parse()
                    .map_err(|_| format!("“{step}” is not a place in a list."))?;
                if i == list.len() && list.len() < MAX_ITEMS {
                    list.push(json!({}));
                }
                list.get_mut(i)
                    .ok_or_else(|| format!("The list has no place {i}."))?
            }
            Value::Object(map) => map.entry(step.clone()).or_insert_with(|| json!({})),
            _ => return Err(format!("“{step}” is inside something that is not data.").into()),
        };
        if last {
            *at = value.v.clone();
            break;
        }
    }
    let parts = std::iter::once(value).chain(into);
    Ok(outputs([("data", Val::from(data, parts))]))
}
