//! Boxes that only change values. They never wait and never touch a file or a model.

use super::ai::slot_value;
use super::{Ctx, Fail, Outcome, Outputs, outputs};
use crate::workflows::catalogue::{cases, slots};
use crate::workflows::value::{Val, as_text, part, steps};
use observatory_ollama::CancelToken;
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// Things one output list may hold.
pub const MAX_ITEMS: usize = 100_000;
/// The longest text a pattern is looked for in.
const MAX_SEARCHED: usize = 1_000_000;
/// The longest pattern, in characters, and the most groups one may have. The search keeps a place
/// for every group at every step of the pattern, so many of both take a lot of memory.
const MAX_PATTERN: usize = 2_000;
const MAX_GROUPS: usize = 32;
/// How long one box may look for its pattern, and how long it may wait for its turn to look.
const SEARCH_TIME: Duration = Duration::from_secs(10);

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

/// A pattern. The engine never backtracks, so finding one match takes at most the length of the
/// text times the size of the pattern. Finding all of them can take that long for each match,
/// so [`search`] can be stopped and has a time limit.
pub fn pattern(text: &str, case: bool) -> Result<Regex, String> {
    if text.is_empty() {
        return Err("Write a pattern first.".to_owned());
    }
    if text.chars().count() > MAX_PATTERN {
        return Err(format!(
            "This pattern is too long (the limit is {} characters).",
            observatory_ollama::grouped(MAX_PATTERN as u64)
        ));
    }
    let re = RegexBuilder::new(text)
        .case_insensitive(!case)
        .multi_line(true)
        .size_limit(1024 * 1024)
        .build()
        .map_err(|_| "This pattern can’t be used. Check its brackets and signs.".to_owned())?;
    // The whole match is the first of them.
    if re.captures_len() - 1 > MAX_GROUPS {
        return Err(format!(
            "This pattern has too many groups in ( ) (the limit is {MAX_GROUPS}). Write (?: ) for those that only hold a part together."
        ));
    }
    Ok(re)
}

/// Whether a search is going, or one that was given up is still finishing.
static SEARCHING: AtomicBool = AtomicBool::new(false);

struct Searching;

impl Drop for Searching {
    fn drop(&mut self) {
        SEARCHING.store(false, Ordering::SeqCst);
    }
}

const STEP: Duration = Duration::from_millis(20);

/// Waits until no other search is going. `waiting` is told when that takes a moment, and when it
/// is over.
fn turn(cancel: &CancelToken, limit: Duration, waiting: &dyn Fn(bool)) -> Result<Searching, Fail> {
    let until = Instant::now() + limit;
    let mut told = false;
    while SEARCHING.swap(true, Ordering::SeqCst) {
        if cancel.is_cancelled() {
            return Err(Fail::Stopped);
        }
        if Instant::now() >= until {
            return Err(
                "An earlier search is still finishing, so this one could not start. Try again in a moment."
                    .into(),
            );
        }
        if !told {
            told = true;
            waiting(true);
        }
        std::thread::sleep(STEP);
    }
    let mine = Searching;
    if told {
        waiting(false);
    }
    Ok(mine)
}

/// Says on the box why it waits.
fn say_waiting(ctx: &Ctx<'_>, waiting: bool) {
    super::model::note(
        ctx,
        if waiting {
            json!("Waiting: an earlier search is still finishing")
        } else {
            Value::Null
        },
    );
}

/// The first `most` matches: of each the first group that took part, or all of it.
///
/// The engine can't be interrupted within one match, so it works on a thread of its own and the
/// box waits for it. Stop and the time limit end the box at once; the thread ends after the
/// match it is at. The next search waits for that ([`turn`]), so there is never more than one.
fn search(
    re: Regex,
    text: String,
    most: usize,
    cancel: &CancelToken,
    limit: Duration,
    waiting: &dyn Fn(bool),
) -> Result<Vec<String>, Fail> {
    if text.len() > MAX_SEARCHED {
        return Err(
            "This text is too long to look for a pattern in (the limit is 1 MB). Cut it into parts first."
                .into(),
        );
    }
    let working = turn(cancel, SEARCH_TIME, waiting)?;
    let given_up = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&given_up);
    let (send, found) = channel();
    std::thread::Builder::new()
        .name("workflow-pattern".to_owned())
        .spawn(move || {
            let mut all = Vec::new();
            for c in re.captures_iter(&text).take(most) {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let part = c.iter().skip(1).flatten().next().or_else(|| c.get(0));
                all.extend(part.map(|m| m.as_str().to_owned()));
            }
            drop(working);
            let _ = send.send(all);
        })
        .map_err(|e| format!("The search could not start: {e}"))?;
    let until = Instant::now() + limit;
    loop {
        match found.recv_timeout(STEP) {
            Ok(all) => return Ok(all),
            Err(RecvTimeoutError::Disconnected) => {
                return Err("The search ended unexpectedly.".into());
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        let stopped = cancel.is_cancelled();
        if stopped || Instant::now() >= until {
            given_up.store(true, Ordering::Relaxed);
            return Err(if stopped {
                Fail::Stopped
            } else {
                "This pattern takes too long on this text. Make it more exact, or use a shorter text."
                    .into()
            });
        }
    }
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
        "matches" => {
            let re = pattern(than, s.on("case"))?;
            let say = |waiting| say_waiting(ctx, waiting);
            !search(re, text, 1, ctx.cancel(), SEARCH_TIME, &say)?.is_empty()
        }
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
    let re = pattern(s.text("pattern"), s.on("case"))?;
    let say = |waiting| say_waiting(ctx, waiting);
    let found = search(re, value.text(), MAX_ITEMS, ctx.cancel(), SEARCH_TIME, &say)?;
    let found: Vec<Value> = found.into_iter().map(Value::String).collect();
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Every search here goes through the whole rest of the text and gives one letter.
    const SLOW: &str = ".*[^A-Z]|[A-Z]";

    #[test]
    fn a_search_ends_at_its_time_limit_or_when_stopped() {
        let text = "A".repeat(900_000);
        let slow = || pattern(SLOW, true).unwrap();
        // Stopped while it searches.
        let stopped = CancelToken::new();
        let later = stopped.clone();
        let began = Instant::now();
        let stopper = std::thread::spawn(move || {
            while !SEARCHING.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            std::thread::sleep(Duration::from_millis(100));
            later.cancel();
        });
        let ended = search(
            slow(),
            text.clone(),
            MAX_ITEMS,
            &stopped,
            SEARCH_TIME,
            &|_| {},
        );
        assert_eq!(ended, Err(Fail::Stopped));
        stopper.join().unwrap();
        let limit = Duration::from_millis(200);
        let ended = search(
            slow(),
            text.clone(),
            MAX_ITEMS,
            &CancelToken::new(),
            limit,
            &|_| {},
        );
        assert!(matches!(ended, Err(Fail::Error(why)) if why.contains("too long")));
        assert!(began.elapsed() < Duration::from_secs(5));
        // One that was given up does not stand in the way of the next.
        let next = search(
            slow(),
            "aAb".to_owned(),
            5,
            &CancelToken::new(),
            SEARCH_TIME,
            &|_| {},
        );
        assert_eq!(next, Ok(vec!["aAb".to_owned()]));
    }

    #[test]
    fn a_text_over_the_limit_is_refused() {
        let text = "a".repeat(MAX_SEARCHED + 1);
        let ended = search(
            pattern("a", true).unwrap(),
            text,
            1,
            &CancelToken::new(),
            SEARCH_TIME,
            &|_| {},
        );
        assert!(matches!(ended, Err(Fail::Error(why)) if why.contains("1 MB")));
    }

    #[test]
    fn a_search_waits_its_turn_only_so_long_and_says_why() {
        let cancel = CancelToken::new();
        let earlier = turn(&cancel, SEARCH_TIME, &|_| {}).unwrap();
        let told = std::sync::Mutex::new(Vec::new());
        let say = |waiting| told.lock().unwrap().push(waiting);
        let ended = turn(&cancel, Duration::from_millis(60), &say).map(|_| ());
        assert!(
            matches!(&ended, Err(Fail::Error(why)) if why.starts_with("An earlier search is still finishing")),
            "{ended:?}"
        );
        assert_eq!(*told.lock().unwrap(), [true], "told once");
        // Its turn comes when the earlier one is done.
        let ended = std::thread::scope(|scope| {
            scope.spawn(|| {
                while told.lock().unwrap().len() < 2 {
                    std::thread::yield_now();
                }
                drop(earlier);
            });
            turn(&cancel, SEARCH_TIME, &say).map(|_| ())
        });
        assert_eq!(ended, Ok(()));
        assert_eq!(*told.lock().unwrap(), [true, true, false]);
    }

    #[test]
    fn a_pattern_has_a_longest_length_and_a_most_groups() {
        assert!(pattern(&"é".repeat(MAX_PATTERN), true).is_ok());
        let why = pattern(&"é".repeat(MAX_PATTERN + 1), true).unwrap_err();
        assert!(why.contains("2,000 characters"), "{why}");
        assert!(pattern(&"(a)".repeat(MAX_GROUPS), true).is_ok());
        assert!(pattern(&"(?:a)".repeat(MAX_GROUPS + 1), true).is_ok());
        let why = pattern(&"(a)".repeat(MAX_GROUPS + 1), true).unwrap_err();
        assert!(why.contains("too many groups"), "{why}");
    }
}
