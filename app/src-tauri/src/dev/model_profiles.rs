//! H1: model-family tool profiles. How Developer mode works with one model: whether it calls
//! tools through Ollama, whether it thinks during tool steps, a few extra prompt lines for that
//! family's habits, and how many lookups one reply may use.
//!
//! The family is chosen from Ollama's own metadata (`/api/show`): `details.family` first (for
//! example `qwen35`, `qwen4exp`, `gemma4`, `llama`), then the model's name. Whether native tool
//! calling works comes from Ollama's `tools` capability, which Ollama sets from the model's chat
//! template; without it there is no fallback that reads tool calls out of plain text (that would
//! be a new attack surface and the bench has no model that needs it), so Developer-mode lookups
//! are simply off for that model and the reply is a normal chat.
//!
//! The owner can override any of it per model (Settings › Generation, "Tool use"), stored as
//! `perModel[<model>].tools`, with a reset. Nothing here can loosen a limit: the budget is
//! never above Settings › Developer's "Lookups per reply" (1 to 50), and the hard caps (calls
//! per response, reply size, tool time limit) live in the turn loop, untouched.

use observatory_chats::{JsonObject, JsonValue};
use observatory_ollama::ModelDetails;
use serde_json::{Value, json};

/// Thinking during Developer-mode tool steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thinking {
    /// Never (fastest).
    Off,
    /// Every request of the reply.
    On,
    /// The first request only (the model plans which lookups to make), then off for the
    /// lookups and the answer.
    Plan,
}

impl Thinking {
    pub const ALL: [Self; 3] = [Self::Off, Self::Plan, Self::On];

    pub fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
            Self::Plan => "plan",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == s)
    }

    /// Whether request number `round` (0 = the first) of a reply thinks.
    pub fn thinks_at(self, round: usize) -> bool {
        match self {
            Self::Off => false,
            Self::On => true,
            Self::Plan => round == 0,
        }
    }
}

/// How the model calls tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Calling {
    /// Ollama's own tool calling (the model's template supports it).
    Native,
    /// No tools for this model: Developer mode answers like a normal chat.
    Off,
}

impl Calling {
    pub fn id(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Off => "off",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Native, Self::Off].into_iter().find(|c| c.id() == s)
    }
}

/// One family's defaults.
#[derive(Debug)]
pub struct Family {
    pub id: &'static str,
    pub label: &'static str,
    /// What this profile does, in plain words (Settings shows it).
    pub description: &'static str,
    pub thinking: Thinking,
    pub budget: u64,
    /// Extra lines for the Developer-mode prompt, for this family's habits.
    pub notes: &'static [&'static str],
    /// Prefixes of Ollama's `details.family` (lower case) that pick this family.
    families: &'static [&'static str],
    /// Prefixes of the model's name (lower case, after any `namespace/`) that pick it.
    names: &'static [&'static str],
}

pub const GENERIC: &str = "generic";

/// The profiles, most specific first; `generic` is the fallback and matches nothing itself.
pub const FAMILIES: [Family; 5] = [
    Family {
        id: "qwen35",
        label: "Qwen 3 / 3.5",
        description: "Small Qwen models. They call tools well but drift without a plan, so they \
                      think on their first step only, get a reminder that only the listed \
                      tools exist, and have 8 lookups per reply.",
        thinking: Thinking::Plan,
        budget: 8,
        notes: &["Call only the listed tools. Wait for the result before deciding what to fix."],
        families: &["qwen3", "qwen35"],
        names: &["qwen3", "qwen3.5", "qwen35"],
    },
    Family {
        id: "qwen4",
        label: "Qwen 4",
        description: "Qwen 4 models call tools reliably without thinking, so thinking stays off \
                      during lookups (much faster), with 10 lookups per reply.",
        thinking: Thinking::Off,
        budget: 10,
        notes: &[],
        families: &["qwen4"],
        names: &["qwen4"],
    },
    Family {
        id: "gemma4",
        label: "Gemma 3 / 4",
        description: "Gemma models sometimes write a tool call as text instead of calling it, so \
                      they are told to use the tool interface. Thinking off, 8 lookups per reply.",
        thinking: Thinking::Off,
        budget: 8,
        notes: &["Use the tool interface to call tools; never write a tool call as text or code."],
        families: &["gemma3", "gemma4", "gemma"],
        names: &["gemma"],
    },
    Family {
        id: "llama",
        label: "Llama",
        description: "Llama models handle one tool call at a time best, so they are asked to \
                      make one call and wait. No thinking, 6 lookups per reply.",
        thinking: Thinking::Off,
        budget: 6,
        notes: &["Make one tool call at a time and wait for its result."],
        families: &["llama"],
        names: &["llama"],
    },
    Family {
        id: GENERIC,
        label: "Other models",
        description: "Any other model that can call tools in Ollama: thinking off, no extra \
                      prompt lines, 8 lookups per reply.",
        thinking: Thinking::Off,
        budget: 8,
        notes: &[],
        families: &[],
        names: &[],
    },
];

pub fn family(id: &str) -> Option<&'static Family> {
    FAMILIES.iter().find(|f| f.id == id)
}

/// The family Ollama's metadata points to (`generic` when none fits).
pub fn family_for(details: &ModelDetails) -> &'static Family {
    let fam = details.family.as_deref().unwrap_or("").to_ascii_lowercase();
    let name = details.name.to_ascii_lowercase();
    let base = name.rsplit('/').next().unwrap_or(&name);
    let generic = &FAMILIES[FAMILIES.len() - 1];
    if !fam.is_empty()
        && let Some(f) = FAMILIES
            .iter()
            .find(|f| f.families.iter().any(|p| fam.starts_with(p)))
    {
        return f;
    }
    FAMILIES
        .iter()
        .find(|f| f.names.iter().any(|p| base.starts_with(p)))
        .unwrap_or(generic)
}

/// What one reply runs with, after the owner's overrides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolProfile {
    pub family: &'static str,
    /// The family Ollama's metadata picked (the profile used unless overridden).
    pub auto: &'static str,
    pub calling: Calling,
    pub thinking: Thinking,
    /// Lookups per reply, already capped by Settings › Developer's limit.
    pub budget: u64,
    pub notes: &'static [&'static str],
    /// The keys the owner overrode for this model.
    pub overridden: Vec<&'static str>,
}

/// The override keys and the largest budget anyone may set (Settings › Developer's range).
pub const OVERRIDE_KEYS: [&str; 4] = ["profile", "calling", "thinking", "budget"];
pub const MAX_BUDGET: u64 = 50;

/// The profile for `details` with the stored overrides (`perModel[<model>].tools`, possibly
/// missing or hand-edited: anything not valid is ignored), the budget capped by `limit`
/// (Settings › Developer's lookups per reply).
pub fn resolve(details: &ModelDetails, overrides: Option<&JsonValue>, limit: u64) -> ToolProfile {
    let auto = family_for(details);
    let o = overrides.and_then(JsonValue::as_object);
    let text = |k: &str| o.and_then(|o| o.get(k)).and_then(JsonValue::as_str);
    let mut overridden = Vec::new();
    let fam = match text("profile").and_then(family) {
        Some(f) => {
            overridden.push("profile");
            f
        }
        None => auto,
    };
    let calling = match text("calling").and_then(Calling::parse) {
        Some(c) => {
            overridden.push("calling");
            c
        }
        None => Calling::Native,
    };
    let thinking = match text("thinking").and_then(Thinking::parse) {
        Some(t) => {
            overridden.push("thinking");
            t
        }
        None => fam.thinking,
    };
    let budget = match o
        .and_then(|o| o.get("budget"))
        .and_then(JsonValue::as_f64)
        .filter(|n| n.fract() == 0.0 && (1.0..=MAX_BUDGET as f64).contains(n))
    {
        Some(n) => {
            overridden.push("budget");
            n as u64
        }
        None => fam.budget,
    };
    ToolProfile {
        family: fam.id,
        auto: auto.id,
        calling,
        thinking,
        budget: budget.min(limit.max(1)),
        notes: fam.notes,
        overridden,
    }
}

impl ToolProfile {
    /// For the request record ("What was sent") and the bench.
    pub fn to_json(&self) -> Value {
        json!({
            "profile": self.family,
            "auto": self.auto,
            "calling": self.calling.id(),
            "thinking": self.thinking.id(),
            "budget": self.budget,
            "overridden": self.overridden,
        })
    }
}

/// Checks a change to one model's overrides from Settings: an object of known keys, each a
/// valid value or `null` (back to the profile's default). Returns the changes in order.
pub fn check_changes(value: &Value) -> Result<Vec<(String, Option<JsonValue>)>, String> {
    let Some(o) = value.as_object() else {
        return Err("tools must be an object".to_owned());
    };
    let mut out = Vec::new();
    for (key, v) in o {
        if !OVERRIDE_KEYS.contains(&key.as_str()) {
            return Err(format!("Unknown tool setting: {key}"));
        }
        if v.is_null() {
            out.push((key.clone(), None));
            continue;
        }
        let ok = match key.as_str() {
            "profile" => v.as_str().and_then(family).is_some(),
            "calling" => v.as_str().and_then(Calling::parse).is_some(),
            "thinking" => v.as_str().and_then(Thinking::parse).is_some(),
            _ => v
                .as_f64()
                .is_some_and(|n| n.fract() == 0.0 && (1.0..=MAX_BUDGET as f64).contains(&n)),
        };
        if !ok {
            return Err(match key.as_str() {
                "profile" => format!(
                    "Tool profile must be one of: {}",
                    FAMILIES.iter().map(|f| f.id).collect::<Vec<_>>().join(", ")
                ),
                "calling" => "Tool calling must be native or off".to_owned(),
                "thinking" => "Thinking during lookups must be off, plan or on".to_owned(),
                _ => format!("Lookup budget must be a whole number from 1 to {MAX_BUDGET}"),
            });
        }
        out.push((
            key.clone(),
            Some(if key == "budget" {
                JsonValue::from(v.as_f64().unwrap_or(1.0) as u64)
            } else {
                JsonValue::from(v.clone())
            }),
        ));
    }
    Ok(out)
}

/// Applies checked changes to the stored overrides; `None` when nothing is left.
pub fn apply_changes(
    existing: Option<&JsonValue>,
    changes: Vec<(String, Option<JsonValue>)>,
) -> Option<JsonObject> {
    let mut o = existing
        .and_then(JsonValue::as_object)
        .cloned()
        .unwrap_or_default();
    for (key, value) in changes {
        match value {
            Some(v) => {
                o.insert(key, v);
            }
            None => {
                o.remove(&key);
            }
        }
    }
    (!o.is_empty()).then_some(o)
}

/// Every profile and its defaults, plus the one Ollama's metadata picks for `details`
/// (Settings' "Tool use" card).
pub fn families_json(details: &ModelDetails) -> Value {
    json!({
        "auto": family_for(details).id,
        "nativeTools": details.tools,
        "canThink": details.thinking,
        "families": FAMILIES.iter().map(|f| json!({
            "id": f.id,
            "label": f.label,
            "description": f.description,
            "thinking": f.thinking.id(),
            "budget": f.budget,
            "notes": f.notes,
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn details(name: &str, family: Option<&str>) -> ModelDetails {
        ModelDetails {
            name: name.to_owned(),
            family: family.map(str::to_owned),
            parameter_size: None,
            quantization: None,
            format: None,
            max_context: None,
            configured_context: None,
            parameters: serde_json::Map::new(),
            capabilities: vec!["tools".to_owned()],
            vision: false,
            tools: true,
            thinking: true,
            shape: Default::default(),
        }
    }

    #[test]
    fn the_family_comes_from_ollamas_metadata_then_the_name() {
        let pick = |name, fam| family_for(&details(name, fam)).id;
        // What Ollama reports for the bench models and the owner's others (2026-12-10).
        assert_eq!(pick("example-qwen3.5-9b:32k", Some("qwen35")), "qwen35");
        assert_eq!(pick("example-qwen4:32k", Some("qwen4exp")), "qwen4");
        assert_eq!(pick("gemma4:12b", Some("gemma4")), "gemma4");
        assert_eq!(pick("llama3.2:3b", Some("llama")), "llama");
        assert_eq!(pick("qwen3:8b", Some("qwen3")), "qwen35");
        // No family: the name decides; neither: generic.
        assert_eq!(pick("hf.co/someone/Qwen4-9B-GGUF:Q4", None), "qwen4");
        assert_eq!(pick("mistral-small:24b", Some("mistral3")), GENERIC);
        assert_eq!(pick("whatever", None), GENERIC);
    }

    #[test]
    fn overrides_win_but_never_pass_the_lookup_limit() {
        let d = details("qwen3.5:9b", Some("qwen35"));
        let p = resolve(&d, None, 10);
        assert_eq!(
            (p.family, p.thinking, p.budget, p.calling),
            ("qwen35", Thinking::Plan, 8, Calling::Native)
        );
        assert!(p.overridden.is_empty());
        let o = JsonValue::from(json!({"thinking": "on", "budget": 30, "profile": "qwen4"}));
        let p = resolve(&d, Some(&o), 10);
        assert_eq!(p.family, "qwen4");
        assert_eq!(p.auto, "qwen35");
        assert_eq!(p.thinking, Thinking::On);
        // Settings › Developer's limit stays the ceiling.
        assert_eq!(p.budget, 10);
        assert_eq!(resolve(&d, Some(&o), 50).budget, 30);
        // A hand-edited file: bad values are ignored, not trusted.
        let bad = JsonValue::from(json!({"thinking": "max", "budget": 999, "calling": 1}));
        let p = resolve(&d, Some(&bad), 50);
        assert_eq!(
            (p.thinking, p.budget, p.calling),
            (Thinking::Plan, 8, Calling::Native)
        );
        assert!(p.overridden.is_empty());
    }

    #[test]
    fn plan_thinks_on_the_first_request_only() {
        assert!(Thinking::Plan.thinks_at(0));
        assert!(!Thinking::Plan.thinks_at(1));
        assert!(Thinking::On.thinks_at(5));
        assert!(!Thinking::Off.thinks_at(0));
    }

    #[test]
    fn changes_are_checked_and_null_resets_a_key() {
        let c = check_changes(&json!({"thinking": "on", "budget": 4})).unwrap();
        let stored = apply_changes(None, c).unwrap();
        assert_eq!(stored.get("budget").and_then(JsonValue::as_u64), Some(4));
        let c = check_changes(&json!({"thinking": null, "budget": null})).unwrap();
        assert!(apply_changes(Some(&JsonValue::Object(stored)), c).is_none());
        for bad in [
            json!({"budget": 0}),
            json!({"budget": 51}),
            json!({"budget": 2.5}),
            json!({"thinking": "always"}),
            json!({"profile": "gpt"}),
            json!({"calling": "text"}),
            json!({"colour": "red"}),
            json!([1]),
        ] {
            assert!(check_changes(&bad).is_err(), "{bad}");
        }
    }
}
