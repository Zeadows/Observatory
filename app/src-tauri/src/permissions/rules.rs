//! Saved permission rules ("Always for this folder"), kept in `settings.json` under
//! Observatory's own key [`RULES_KEY`] (only a backup restore can bring one back; the LOCAL
//! import was removed in Polish C).
//!
//! A rule is `{effect, capability, tool, scope, addedAt}`. Only `allow` rules are created by
//! the app today (the ask card's "Always for this folder", after a native confirmation); the
//! engine also honours `ask` and `deny` rules, so a hand-edited file or a later feature can
//! add stricter ones. A rule never widens the workspace: an allow rule for a folder that is
//! not (or no longer) a workspace folder does nothing, because "outside the workspace" is
//! denied before any rule is looked at.
//!
//! The list is read and checked every time it is used: malformed entries are ignored, never
//! repaired on disk.

use super::model::{Capability, Decision, Scope};
use observatory_chats::{JsonValue, Settings};
use serde_json::{Value, json};

/// Observatory's own top-level settings key.
pub const RULES_KEY: &str = "permissionRules";
/// The most rules kept; adding beyond this is refused (the Settings list stays readable).
pub const MAX_RULES: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedRule {
    pub effect: Decision,
    pub capability: Capability,
    /// The one tool it applies to (approvals are bound to the tool, not only the capability).
    pub tool: String,
    pub scope: Scope,
    pub added_at: String,
}

impl SavedRule {
    pub fn removal_raises_access(&self) -> bool {
        self.effect != Decision::Allow
    }

    pub fn description(&self) -> String {
        let effect = match self.effect {
            Decision::Allow => "Always allow",
            Decision::Ask => "Always ask before",
            Decision::Deny => "Never allow",
        };
        format!("{effect} {} in {}", self.tool, self.scope.text())
    }

    /// Whether two rules are about the same thing (effect, capability, tool, scope).
    pub fn same_target(&self, other: &SavedRule) -> bool {
        self.effect == other.effect
            && self.capability == other.capability
            && self.tool == other.tool
            && same_scope(&self.scope, &other.scope)
    }

    pub fn to_json(&self) -> Value {
        let (kind, text) = match &self.scope {
            Scope::Folder(p) => ("folder", p.as_str()),
            Scope::Host(h) => ("host", h.as_str()),
            Scope::Server(s) => ("server", s.as_str()),
        };
        json!({
            "effect": self.effect.id(),
            "capability": self.capability.id(),
            "tool": self.tool,
            "scopeKind": kind,
            "scope": text,
            "addedAt": self.added_at,
        })
    }

    fn to_stored(&self) -> JsonValue {
        JsonValue::from(self.to_json())
    }

    /// A rule from stored or page JSON; `None` when anything is missing or unknown.
    pub fn from_json(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        let text = |k: &str| o.get(k).and_then(Value::as_str);
        let scope_text = text("scope")?.trim();
        if scope_text.is_empty() || scope_text.encode_utf16().count() > 1000 {
            return None;
        }
        let scope = match text("scopeKind").unwrap_or("folder") {
            "folder" => Scope::folder(scope_text),
            "host" => Scope::host(scope_text),
            "server" => Scope::Server(scope_text.to_owned()),
            _ => return None,
        };
        let tool = text("tool")?;
        if tool.is_empty() || tool.len() > 64 {
            return None;
        }
        Some(Self {
            effect: Decision::parse(text("effect")?)?,
            capability: Capability::parse(text("capability")?)?,
            tool: tool.to_owned(),
            scope,
            added_at: text("addedAt")
                .unwrap_or_default()
                .chars()
                .take(40)
                .collect(),
        })
    }
}

fn same_scope(a: &Scope, b: &Scope) -> bool {
    a.covers(b) && b.covers(a)
}

/// The rules in `settings`, checked (malformed entries left out, at most [`MAX_RULES`]).
pub fn saved_rules(settings: &Settings) -> Vec<SavedRule> {
    let Some(list) = settings.get(RULES_KEY).and_then(JsonValue::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|v| SavedRule::from_json(&v.to_serde_json()))
        .take(MAX_RULES)
        .collect()
}

fn store(settings: &mut Settings, rules: &[SavedRule]) {
    settings.set(
        RULES_KEY,
        JsonValue::Array(rules.iter().map(SavedRule::to_stored).collect()),
    );
}

/// Adds a rule unless the same one is there. Err when the list is full.
pub fn add_rule(settings: &mut Settings, rule: SavedRule) -> Result<(), String> {
    let mut rules = saved_rules(settings);
    if rules.iter().any(|r| r.same_target(&rule)) {
        return Ok(());
    }
    if rules.len() >= MAX_RULES {
        return Err(format!(
            "Up to {MAX_RULES} saved permissions. Remove some in Settings › Developer first."
        ));
    }
    rules.push(rule);
    store(settings, &rules);
    Ok(())
}

/// Removes every rule about the same target as `rule`. Returns how many went.
pub fn remove_rule(settings: &mut Settings, rule: &SavedRule) -> usize {
    let rules = saved_rules(settings);
    let kept: Vec<SavedRule> = rules
        .iter()
        .filter(|r| !r.same_target(rule))
        .cloned()
        .collect();
    let removed = rules.len() - kept.len();
    store(settings, &kept);
    removed
}

/// Removes every saved rule (Reset all). Returns how many there were.
pub fn reset_rules(settings: &mut Settings) -> usize {
    let n = saved_rules(settings).len();
    settings.set(RULES_KEY, JsonValue::Array(Vec::new()));
    n
}

/// The rules as the page gets them.
pub fn rules_json(rules: &[SavedRule]) -> Value {
    Value::Array(rules.iter().map(SavedRule::to_json).collect())
}
