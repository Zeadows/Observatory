//! The switches and the budget: one settings key, each field with a default.

use observatory_chats::{JsonValue, Settings};
use serde_json::{Value, json};

pub const KEY: &str = "memory";

const TOKENS_DEFAULT: u64 = 600;
const TOKENS_MIN: u64 = 100;
const TOKENS_MAX: u64 = 4_000;
const SWITCHES: [&str; 3] = ["about", "project", "propose"];
const TOKENS: &str = "answerTokens";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemorySettings {
    /// The notes about me go with every chat on this PC.
    pub about: bool,
    /// A project's notes go with the Coding chats that have its folder.
    pub project: bool,
    /// The model may propose a note for the project (I approve each one).
    pub propose: bool,
    /// The most tokens of notes sent with one message.
    pub answer_tokens: u64,
}

/// Every field, from `value` where it is usable, else its default.
fn complete(value: Option<&Value>) -> Value {
    let field = |key: &str| value.and_then(|v| v.get(key));
    let mut out = json!({});
    for key in SWITCHES {
        out[key] = json!(field(key).and_then(Value::as_bool).unwrap_or(false));
    }
    out[TOKENS] = json!(
        field(TOKENS)
            .and_then(Value::as_u64)
            .filter(|n| (TOKENS_MIN..=TOKENS_MAX).contains(n))
            .unwrap_or(TOKENS_DEFAULT)
    );
    out
}

/// Checks the page's value (`null` puts the defaults back).
pub fn validate(value: &Value) -> Result<Value, String> {
    if value.is_null() {
        return Ok(complete(None));
    }
    let fields = value
        .as_object()
        .ok_or("The memory settings must be an object.")?;
    for (key, v) in fields {
        if SWITCHES.contains(&key.as_str()) {
            if !v.is_boolean() {
                return Err(format!("The memory setting {key} is on or off."));
            }
        } else if key == TOKENS {
            if !v
                .as_u64()
                .is_some_and(|n| (TOKENS_MIN..=TOKENS_MAX).contains(&n))
            {
                return Err(format!(
                    "Tokens for each answer must be a whole number from {TOKENS_MIN} to {TOKENS_MAX}."
                ));
            }
        } else {
            return Err(format!("Unknown memory setting: {key}"));
        }
    }
    Ok(complete(Some(value)))
}

pub fn public(settings: &Settings) -> Value {
    complete(settings.get(KEY).map(JsonValue::to_serde_json).as_ref())
}

pub fn read(settings: &Settings) -> MemorySettings {
    let v = public(settings);
    let on = |key: &str| v[key] == true;
    MemorySettings {
        about: on("about"),
        project: on("project"),
        propose: on("project") && on("propose"),
        answer_tokens: v[TOKENS].as_u64().unwrap_or(TOKENS_DEFAULT),
    }
}
