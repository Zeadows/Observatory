//! H1: every Developer-mode tool call is checked against the offered tool's JSON schema before
//! anything runs. A call to a tool that doesn't exist, or with arguments that don't fit, gets one
//! short, precise correction instead of a silent refusal, so a small model can fix its next call.
//! A call identical to one already made in this reply is not run again.
//!
//! Corrections are capped per reply ([`MAX_CORRECTIONS`]) and every one is listed in the request
//! record. Nothing here runs a tool or decides a permission: the permission engine still decides
//! every call at the moment it would run (`turn.rs`).
//!
//! Ollama can't constrain a native tool call to a schema (its `format` option constrains the
//! message text, not tool calls), so validation and correction is the reliable layer here.

use crate::chat::service::js_len;
use crate::dev::tools::js_slice;
use serde_json::{Map, Value};

/// Corrections one reply may send; after that, further bad calls are refused as before and the
/// model has to answer.
pub const MAX_CORRECTIONS: usize = 3;
/// Repeated identical calls one reply may make before lookups stop for it.
pub const MAX_REPEATS: usize = 2;

/// What to do with one call.
#[derive(Clone, Debug, PartialEq)]
pub enum Check {
    /// Run it with these arguments (an object; whole-number text like `"40"` for an integer
    /// argument is taken as the number).
    Run(Value),
    /// Don't run it; send this correction. `kind` is the bench's format-error kind.
    Correct { kind: &'static str, text: String },
}

/// Words in a tool name that mean the model wanted to change something or run something.
const CHANGE_WORDS: [&str; 22] = [
    "write",
    "edit",
    "create",
    "delete",
    "remove",
    "move",
    "rename",
    "patch",
    "apply",
    "replace",
    "insert",
    "append",
    "save",
    "update",
    "mkdir",
    "run",
    "exec",
    "shell",
    "bash",
    "command",
    "terminal",
    "powershell",
];

/// Words in tool names that mean running something.
const RUN_WORDS: [&str; 9] = [
    "run",
    "exec",
    "shell",
    "bash",
    "command",
    "terminal",
    "powershell",
    "pytest",
    "python",
];

/// Common names for the tools we do have, and which of ours does that job (a write tool is only
/// suggested when it was offered).
const ALIASES: [(&str, &str); 28] = [
    ("str_replace", "edit_file"),
    ("replace", "edit_file"),
    ("patch", "edit_file"),
    ("apply_patch", "edit_file"),
    ("edit", "edit_file"),
    ("write", "write_file"),
    ("create_file", "write_file"),
    ("save", "write_file"),
    ("mkdir", "create_folder"),
    ("rename", "move"),
    ("mv", "move"),
    ("rm", "delete"),
    ("read", "read_file"),
    ("open", "read_file"),
    ("cat", "read_file"),
    ("view", "read_file"),
    ("get_file", "read_file"),
    ("grep", "search_text"),
    ("search", "search_text"),
    ("rg", "search_text"),
    ("find_in", "search_text"),
    ("glob", "find_files"),
    ("find", "find_files"),
    ("locate", "find_files"),
    ("ls", "list_folder"),
    ("list", "list_folder"),
    ("dir", "list_folder"),
    ("tree", "list_folder"),
];

/// A tool's argument shape in one line, from its schema: `read_file {"path": "<text>",
/// "start_line": <whole number, optional>}`.
pub fn shape(def: &Value) -> String {
    let name = def
        .pointer("/function/name")
        .and_then(Value::as_str)
        .unwrap_or("?");
    let params = def.pointer("/function/parameters");
    let required: Vec<&str> = params
        .and_then(|p| p.get("required"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let props = params
        .and_then(|p| p.get("properties"))
        .and_then(Value::as_object);
    // Required arguments first (in the schema's order), then the optional ones by name.
    let mut keys: Vec<(&String, &Value)> = props.into_iter().flatten().collect();
    keys.sort_by_key(|(k, _)| {
        (
            required.iter().position(|r| r == k).unwrap_or(usize::MAX),
            (*k).clone(),
        )
    });
    let parts: Vec<String> = keys
        .into_iter()
        .map(|(k, p)| {
            let kind = match p.get("type").and_then(Value::as_str) {
                Some("integer") => "<whole number",
                Some("number") => "<number",
                Some("boolean") => "<true or false",
                Some("array") if matches!(list_of(p), None | Some("string")) => "<list of strings",
                Some("array") => "<list",
                Some("object") => "<object",
                _ => "\"<text",
            };
            let close = if kind.starts_with('"') { ">\"" } else { ">" };
            let optional = if required.contains(&k.as_str()) {
                ""
            } else {
                ", optional"
            };
            format!("\"{k}\": {kind}{optional}{close}")
        })
        .collect();
    format!("{name} {{{}}}", parts.join(", "))
}

/// The type a list's items have, when the schema gives one.
fn list_of(prop: &Value) -> Option<&str> {
    prop.pointer("/items/type").and_then(Value::as_str)
}

fn def_named<'a>(defs: &'a [Value], name: &str) -> Option<&'a Value> {
    defs.iter()
        .find(|d| d.pointer("/function/name").and_then(Value::as_str) == Some(name))
}

fn names_of(defs: &[Value]) -> Vec<&str> {
    defs.iter()
        .filter_map(|d| d.pointer("/function/name").and_then(Value::as_str))
        .collect()
}

/// A model-made name as it may be quoted back: short, one line.
fn quoted(name: &str) -> String {
    let one_line: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    js_slice(one_line.trim(), 40)
}

/// The correction for a call to a tool that isn't offered. `read_only`: Developer mode (every
/// offered file tool only reads).
pub fn unknown_tool(name: &str, defs: &[Value], read_only: bool) -> String {
    let lower = name.to_ascii_lowercase();
    let available = names_of(defs).join(", ");
    let shown = quoted(name);
    if read_only && CHANGE_WORDS.iter().any(|w| lower.contains(w)) {
        return format!(
            "No tool named {shown}: in this mode you can only read files (available: {available}). \
             Nothing can be written, edited or run, so answer with what you found and, if a change \
             is needed, say exactly what to change and where."
        );
    }
    // A command alias has a correction only when the run tool is available.
    if RUN_WORDS.iter().any(|w| lower.contains(w))
        && let Some(def) = def_named(defs, crate::dev::commands::NAME)
    {
        return format!(
            "No tool named {shown}. To run a program, call {}.",
            shape(def)
        );
    }
    if !read_only && RUN_WORDS.iter().any(|w| lower.contains(w)) {
        return format!(
            "No tool named {shown}: commands and tests can't be run here (available: {available}). \
             Check your change by reading the file again, then answer and say how to test it."
        );
    }
    let guess = ALIASES
        .iter()
        .find(|(alias, _)| lower == *alias || lower.starts_with(&format!("{alias}_")))
        .and_then(|(_, ours)| def_named(defs, ours));
    match guess {
        Some(def) => format!(
            "No tool named {shown}. Available: {available}. Did you mean {}?",
            shape(def)
        ),
        None => format!("No tool named {shown}. Available: {available}."),
    }
}

/// Checks one call to an offered tool against its schema. `raw` is the arguments as the model
/// sent them (an object, JSON text, or nothing).
pub fn check_arguments(name: &str, raw: &Value, defs: &[Value]) -> Check {
    let Some(def) = def_named(defs, name) else {
        return Check::Run(raw.clone());
    };
    let fix = |kind: &'static str, what: String| Check::Correct {
        kind,
        text: format!("{what} Call it as {}.", shape(def)),
    };
    let args: Map<String, Value> = match raw {
        Value::Null => Map::new(),
        Value::Object(o) => o.clone(),
        Value::String(s) if s.trim().is_empty() => Map::new(),
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(Value::Object(o)) => o,
            _ => {
                return fix(
                    "bad_json",
                    format!("The arguments for {name} were not a JSON object."),
                );
            }
        },
        _ => {
            return fix(
                "bad_json",
                format!("The arguments for {name} were not a JSON object."),
            );
        }
    };
    // The turn loop replaces arguments over its size limit with a note.
    if args.len() == 1 && args.contains_key("note") && !has_property(def, "note") {
        return fix(
            "oversized_arguments",
            format!("The arguments for {name} were too big."),
        );
    }
    let params = def.pointer("/function/parameters");
    let props = params
        .and_then(|p| p.get("properties"))
        .and_then(Value::as_object);
    let required: Vec<&str> = params
        .and_then(|p| p.get("required"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    // D20: a plug-in's schema is not Observatory's own: an empty text or a list of anything
    // can be right, and the plug-in checks its arguments itself.
    let plugin = name.starts_with(crate::mcp::config::PREFIX);
    let mut out = args.clone();
    for key in &required {
        let blank = match args.get(*key) {
            None => true,
            Some(Value::Null) => !plugin,
            Some(Value::String(s)) => !plugin && s.trim().is_empty(),
            _ => false,
        };
        if blank {
            let unknown: Vec<&str> = args
                .keys()
                .filter(|k| props.is_none_or(|p| !p.contains_key(k.as_str())))
                .map(String::as_str)
                .collect();
            let sent = if unknown.is_empty() {
                String::new()
            } else {
                format!(
                    " You sent {}, which it doesn't take.",
                    unknown
                        .iter()
                        .map(|k| quoted(k))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            return fix("missing_argument", format!("{name} needs \"{key}\".{sent}"));
        }
    }
    for (key, value) in &args {
        let Some(prop) = props.and_then(|p| p.get(key)) else {
            continue; // extra keys are ignored by the tools
        };
        if value.is_null() {
            continue;
        }
        match prop.get("type").and_then(Value::as_str) {
            Some("string") => {
                // A number or true/false for a text argument (a search for 404) is read as text
                // by the tools; a list or an object is not text.
                if value.is_array() || value.is_object() {
                    return fix(
                        "wrong_type",
                        format!("\"{}\" for {name} must be text.", quoted(key)),
                    );
                }
                if let (Some(allowed), Some(v)) = (
                    prop.get("enum").and_then(Value::as_array),
                    out.get(key).and_then(Value::as_str),
                ) && !allowed.iter().any(|a| a.as_str() == Some(v))
                {
                    let list: Vec<&str> = allowed.iter().filter_map(Value::as_str).collect();
                    return fix(
                        "wrong_type",
                        format!("\"{}\" must be one of: {}.", quoted(key), list.join(", ")),
                    );
                }
            }
            Some("array") if plugin && list_of(prop) != Some("string") => {
                if !value.is_array() {
                    return fix(
                        "wrong_type",
                        format!("\"{}\" for {name} must be a list.", quoted(key)),
                    );
                }
            }
            Some("array")
                if !value
                    .as_array()
                    .is_some_and(|items| items.iter().all(Value::is_string)) =>
            {
                return fix(
                    "wrong_type",
                    format!("\"{key}\" for {name} must be a list of strings."),
                );
            }
            Some("integer") => match whole_number(value) {
                Some(n) => {
                    out.insert(key.clone(), Value::from(n));
                }
                None => {
                    return fix(
                        "wrong_type",
                        format!("\"{}\" for {name} must be a whole number.", quoted(key)),
                    );
                }
            },
            _ => {}
        }
    }
    Check::Run(Value::Object(out))
}

fn has_property(def: &Value, key: &str) -> bool {
    def.pointer("/function/parameters/properties")
        .and_then(Value::as_object)
        .is_some_and(|p| p.contains_key(key))
}

/// `40`, `40.0` or `"40"` as 40; anything else `None`.
fn whole_number(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| {
            n.as_f64()
                .filter(|f| f.fract() == 0.0 && f.abs() < 9e15)
                .map(|f| f as i64)
        }),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// A call's identity for spotting repeats: the name and the arguments with keys sorted and text
/// trimmed (so `{"path":"a"}` and `{ "path": "a " }` are the same lookup).
pub fn call_key(name: &str, args: &Value) -> String {
    if name == crate::dev::commands::NAME {
        // Spaces in command arguments are significant. JSON object keys are already sorted.
        return format!("{name}:{args}");
    }
    fn canon(v: &Value, out: &mut String) {
        match v {
            Value::Object(o) => {
                let mut keys: Vec<&String> = o.keys().collect();
                keys.sort();
                out.push('{');
                for k in keys {
                    out.push_str(&serde_json::to_string(k).unwrap_or_default());
                    out.push(':');
                    canon(&o[k], out);
                    out.push(',');
                }
                out.push('}');
            }
            Value::Array(a) => {
                out.push('[');
                for x in a {
                    canon(x, out);
                    out.push(',');
                }
                out.push(']');
            }
            Value::String(s) => out.push_str(&serde_json::to_string(s.trim()).unwrap_or_default()),
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = format!("{name}:");
    canon(args, &mut out);
    out
}

/// What a repeated call gets back.
pub fn repeat_text(name: &str) -> String {
    format!(
        "Not run: you already called {name} with exactly these arguments in this reply, and its \
         result is above. Use that result, or look somewhere else."
    )
}

/// The note when tool use stops for the reply.
pub fn stop_text(reason: StopReason, budgets: &[(&str, usize)]) -> String {
    match reason {
        StopReason::Budget => {
            let caps = budgets
                .iter()
                .filter(|(_, max)| *max > 0)
                .map(|(name, max)| format!("{max} {name}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "You have used all available tools for this reply (limits of {caps}). Answer now with what you have."
            )
        }
        StopReason::Repeats => {
            "Lookups stopped: the same lookup was asked for again. Answer now with what you have."
                .to_owned()
        }
        StopReason::Corrections => format!(
            "Lookups stopped after {MAX_CORRECTIONS} tool calls that could not run. Answer now \
             with what you have."
        ),
    }
}

/// Why lookups stopped for a reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    Budget,
    Repeats,
    Corrections,
}

impl StopReason {
    pub fn id(self) -> &'static str {
        match self {
            Self::Budget => "budget",
            Self::Repeats => "repeats",
            Self::Corrections => "corrections",
        }
    }
}

/// The reminder when few lookups are left (`None` while plenty are).
pub fn nearly_text(left: u64) -> Option<String> {
    match left {
        1 => Some(
            "[1 lookup left in this reply: answer next, unless one more lookup is essential.]"
                .to_owned(),
        ),
        2 => Some("[2 lookups left in this reply: plan to answer soon.]".to_owned()),
        _ => None,
    }
}

pub fn budget_closed_text(kind: &str, limit: usize) -> String {
    format!("You have used all your {kind} for this reply (limit of {limit}).")
}

pub fn reads_closed_text(max_lookups: usize) -> String {
    budget_closed_text("lookups", max_lookups)
}

/// How long a correction may be (UTF-16 units); every correction here is far shorter.
pub const CORRECTION_MAX: usize = 600;

/// A correction cut to [`CORRECTION_MAX`].
pub fn bounded(text: String) -> String {
    if js_len(&text) > CORRECTION_MAX {
        js_slice(&text, CORRECTION_MAX)
    } else {
        text
    }
}

#[cfg(test)]
#[path = "toolcheck_tests.rs"]
mod tests;
