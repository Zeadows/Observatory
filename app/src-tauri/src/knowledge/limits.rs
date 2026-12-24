//! The limits on collections and answers: one settings key, each with a default and a range.

use observatory_chats::{JsonValue, Settings};
use serde_json::{Value, json};

pub const KEY: &str = "knowledgeLimits";

/// `(key, name, default, lowest, highest)`.
const FIELDS: [(&str, &str, u64, u64, u64); 4] = [
    ("fileMib", "The biggest file (MiB)", 20, 1, 100),
    ("files", "Files in a collection", 2_000, 1, 10_000),
    ("passages", "Passages in a collection", 10_000, 100, 50_000),
    ("answerTokens", "Tokens for each answer", 1_500, 300, 6_000),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The biggest file that is read.
    pub file_mib: u64,
    /// Files in one collection.
    pub files: usize,
    /// Passages in one collection.
    pub passages: usize,
    /// Tokens of passages sent with one question.
    pub answer_tokens: u64,
}

/// Every field, from `value` where it is usable, else its default.
fn complete(value: Option<&Value>) -> Value {
    let mut out = json!({});
    for (key, _, default, min, max) in FIELDS {
        out[key] = json!(
            value
                .and_then(|v| v.get(key))
                .and_then(Value::as_u64)
                .filter(|n| (min..=max).contains(n))
                .unwrap_or(default)
        );
    }
    out
}

/// Checks the page's value (`null` puts the defaults back).
pub fn validate(value: &Value) -> Result<Value, String> {
    if value.is_null() {
        return Ok(complete(None));
    }
    let fields = value
        .as_object()
        .ok_or("Knowledge limits must be an object.")?;
    for (key, n) in fields {
        let (_, name, _, min, max) = FIELDS
            .iter()
            .find(|(k, ..)| k == key)
            .ok_or_else(|| format!("Unknown knowledge limit: {key}"))?;
        if !n.as_u64().is_some_and(|n| (*min..=*max).contains(&n)) {
            return Err(format!(
                "{name} must be a whole number from {min} to {max}."
            ));
        }
    }
    Ok(complete(Some(value)))
}

pub fn public(settings: &Settings) -> Value {
    complete(settings.get(KEY).map(JsonValue::to_serde_json).as_ref())
}

pub fn read(settings: &Settings) -> Limits {
    let v = public(settings);
    let n = |key: &str| v[key].as_u64().unwrap_or(0);
    Limits {
        file_mib: n("fileMib"),
        files: n("files") as usize,
        passages: n("passages") as usize,
        answer_tokens: n("answerTokens"),
    }
}
