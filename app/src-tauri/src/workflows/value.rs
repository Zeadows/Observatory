//! What goes through a wire: a JSON value, and where it came from.
//!
//! `typed` is true only for what I typed for this workflow (a Text box, a variable, an answer).
//! Everything else is data: it never goes into a prompt as if it were an instruction.
//! `private` is true for text from a file, a folder or a collection, and for everything made from
//! it. It never goes to another computer.

use super::catalogue::Kind;
use serde_json::{Value, json};

/// The longest text or biggest list one output may hold.
pub const MAX_VALUE_BYTES: usize = 8 * 1024 * 1024;
/// How deep lists and data may sit in each other. Everything that walks a value counts on it.
const MAX_NESTED: usize = 100;
const PREVIEW: usize = 600;

#[derive(Clone, Debug, PartialEq)]
pub struct Val {
    pub v: Value,
    pub typed: bool,
    pub private: bool,
}

impl Val {
    /// Something I typed.
    pub fn typed(v: impl Into<Value>) -> Self {
        Self {
            v: v.into(),
            typed: true,
            private: false,
        }
    }

    /// Read from my files.
    pub fn private(v: impl Into<Value>) -> Self {
        Self {
            v: v.into(),
            typed: false,
            private: true,
        }
    }

    /// Made from `parts`: typed only when all of them were, private when any of them was.
    pub fn from<'a>(v: impl Into<Value>, parts: impl IntoIterator<Item = &'a Val>) -> Self {
        let mut out = Self::typed(v);
        for p in parts {
            out.typed &= p.typed;
            out.private |= p.private;
        }
        out
    }

    /// The same, but never typed (a model wrote it).
    pub fn written(mut self) -> Self {
        self.typed = false;
        self
    }

    pub fn text(&self) -> String {
        as_text(&self.v)
    }

    pub fn preview(&self) -> Value {
        let text = self.text();
        let chars = text.chars().count();
        json!({
            "kind": kind_of(&self.v).name(),
            "text": text.chars().take(PREVIEW).collect::<String>(),
            "chars": chars,
            "items": self.v.as_array().map(Vec::len),
            "cut": chars > PREVIEW,
        })
    }
}

pub fn kind_of(v: &Value) -> Kind {
    match v {
        Value::String(_) | Value::Null => Kind::Text,
        Value::Number(_) => Kind::Number,
        Value::Bool(_) => Kind::Toggle,
        Value::Array(_) => Kind::List,
        Value::Object(_) => Kind::Data,
    }
}

/// A value as a text: a list of plain things is one on each line, other data is JSON.
pub fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.to_owned(),
        Value::Number(n) => number_text(n),
        Value::Array(list) if !list.iter().any(|v| v.is_object() || v.is_array()) => {
            list.iter().map(as_text).collect::<Vec<_>>().join("\n")
        }
        Value::Array(_) | Value::Object(_) => serde_json::to_string_pretty(v).unwrap_or_default(),
    }
}

/// 3 rather than 3.0.
fn number_text(n: &serde_json::Number) -> String {
    match n.as_f64() {
        Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 1e15 => format!("{f:.0}"),
        _ => n.to_string(),
    }
}

/// `v` as an input of kind `to` gets it, or why it can't be.
pub fn coerce(v: Value, to: Kind) -> Result<Value, String> {
    let has = kind_of(&v);
    let fine = match to {
        Kind::Any => true,
        Kind::Text => return Ok(Value::String(as_text(&v))),
        Kind::Data => matches!(has, Kind::Data | Kind::List),
        _ => has == to,
    };
    if fine {
        return Ok(v);
    }
    Err(format!("it got {}, not {}", has.name(), to.name()))
}

/// Why a value may not go on a wire, if it may not.
pub fn refused(v: &Value) -> Option<&'static str> {
    fn deeper(v: &Value, left: usize) -> bool {
        match v {
            Value::Array(list) => left == 0 || list.iter().any(|v| deeper(v, left - 1)),
            Value::Object(map) => left == 0 || map.values().any(|v| deeper(v, left - 1)),
            _ => false,
        }
    }
    if deeper(v, MAX_NESTED) {
        Some("It made data nested too deeply (100 levels).")
    } else if size(v) > MAX_VALUE_BYTES {
        Some("It made more than one wire can carry (8 MB).")
    } else {
        None
    }
}

/// About how much memory a value takes.
pub fn size(v: &Value) -> usize {
    16 + match v {
        Value::String(s) => s.len(),
        Value::Array(list) => list.iter().map(size).sum(),
        Value::Object(map) => map.iter().map(|(k, v)| k.len() + size(v)).sum(),
        _ => 0,
    }
}

/// One part of a value by a path such as `items.0.title` or `items[0].title`.
pub fn part<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    steps(path).iter().try_fold(v, |at, step| match at {
        Value::Array(list) => list.get(step.parse::<usize>().ok()?),
        Value::Object(map) => map.get(step),
        _ => None,
    })
}

pub fn steps(path: &str) -> Vec<String> {
    path.replace('[', ".")
        .replace(']', "")
        .split('.')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
