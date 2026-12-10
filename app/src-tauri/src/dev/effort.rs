use crate::dev::model_profiles::{Thinking, ToolProfile};
use observatory_chats::{JsonObject, JsonValue, Settings};
use serde_json::{Value, json};

pub const DEFAULT_KEY: &str = "effort";
pub const CHATS_KEY: &str = "chatEffort";
pub const DETAIL_KEY: &str = "transcriptDetail";
pub const DETAILS: [&str; 4] = ["focus", "normal", "thinking", "verbose"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Effort {
    Low,
    #[default]
    Medium,
    High,
}

impl Effort {
    pub const ALL: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    pub fn id(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.id() == id)
    }

    pub fn for_chat(settings: &Settings, chat: Option<&str>) -> Self {
        let overrides = settings.get(CHATS_KEY).and_then(JsonValue::as_object);
        overrides
            .and_then(|m| m.get(chat.unwrap_or("next")))
            .or_else(|| settings.get(DEFAULT_KEY))
            .and_then(JsonValue::as_str)
            .and_then(Self::parse)
            .unwrap_or_default()
    }

    pub fn bundle(self, settings: &Settings, model: &str, profile: &ToolProfile) -> Bundle {
        let (lookups, changes, commands, steps, checks, thinking) = match self {
            Self::Low => (4, 5, 3, 6, 0, "off"),
            Self::Medium => (profile.budget, 20, 10, 20, 1, "recover"),
            Self::High => (profile.budget * 2, 40, 20, 50, 2, "review"),
        };
        let prefs = settings
            .per_model()
            .get(model)
            .and_then(JsonValue::as_object);
        let thinking_choice = prefs
            .and_then(|p| p.get("think"))
            .and_then(JsonValue::as_bool)
            .map(|on| if on { "on" } else { "off" });
        let overrides = prefs
            .and_then(|p| p.get("effort"))
            .and_then(JsonValue::as_object)
            .and_then(|e| e.get(self.id()))
            .and_then(JsonValue::as_object);
        let value = |k| overrides.and_then(|o| o.get(k));
        let n = |k, fallback, min, max| {
            value(k)
                .and_then(JsonValue::as_u64)
                .filter(|n| (min..=max).contains(n))
                .unwrap_or(fallback)
        };
        let old_thinking =
            profile
                .overridden
                .contains(&"thinking")
                .then_some(match profile.thinking {
                    Thinking::Off => "off",
                    Thinking::Plan => "plan",
                    Thinking::On => "on",
                });
        Bundle {
            level: self,
            lookups: n("lookups", lookups, 1, 50).min(settings.max_lookups()),
            changes: n("changes", changes, 1, 40) as usize,
            commands: n("commands", commands, 1, 20).min(
                settings
                    .get(crate::dev::commands::LIMITS)
                    .and_then(JsonValue::as_object)
                    .and_then(|o| o.get("perReply"))
                    .and_then(JsonValue::as_u64)
                    .filter(|n| (1..=20).contains(n))
                    .unwrap_or(20),
            ) as usize,
            steps: n("steps", steps, 1, 50) as usize,
            checks: n("checks", checks, 0, 2) as usize,
            review: value("review")
                .and_then(JsonValue::as_bool)
                .unwrap_or(self == Self::High),
            thinking: thinking_choice
                .or_else(|| {
                    value("thinking")
                        .and_then(JsonValue::as_str)
                        .and_then(valid_thinking)
                })
                .or(old_thinking)
                .unwrap_or(thinking),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Bundle {
    pub level: Effort,
    pub lookups: u64,
    pub changes: usize,
    pub commands: usize,
    pub steps: usize,
    pub checks: usize,
    pub review: bool,
    pub thinking: &'static str,
}

impl Bundle {
    pub fn thinks(&self, round: usize, failed: bool, review: bool) -> bool {
        match self.thinking {
            "off" => false,
            "on" => true,
            "recover" => round == 0 || failed,
            "review" => round == 0 || review,
            _ => Thinking::Plan.thinks_at(round),
        }
    }

    pub fn json(&self) -> Value {
        json!({"effort": self.level.id(), "lookups": self.lookups, "changes": self.changes,
            "commands": self.commands, "steps": self.steps, "checks": self.checks,
            "review": self.review, "thinking": self.thinking})
    }
}

pub fn valid_thinking(value: &str) -> Option<&'static str> {
    ["off", "plan", "recover", "review", "on"]
        .into_iter()
        .find(|v| *v == value)
}

pub fn set_chat(settings: &mut Settings, chat: Option<&str>, level: Option<Effort>) {
    let mut values = settings
        .get(CHATS_KEY)
        .and_then(JsonValue::as_object)
        .cloned()
        .unwrap_or_default();
    let key = chat.unwrap_or("next");
    if let Some(level) = level {
        values.insert(key, level.id());
    } else {
        values.remove(key);
    }
    settings.set(CHATS_KEY, values);
}

pub fn adopt_next(settings: &mut Settings, chat: &str) {
    if let Some(mut values) = settings
        .get(CHATS_KEY)
        .and_then(JsonValue::as_object)
        .cloned()
        && let Some(level) = values.remove("next")
    {
        values.insert(chat, level);
        settings.set(CHATS_KEY, values);
    }
}

pub fn validate_overrides(value: &Value, patch: bool) -> Result<JsonObject, String> {
    let levels = value
        .as_object()
        .ok_or("Effort overrides must be an object.")?;
    for (level, fields) in levels {
        Effort::parse(level).ok_or("Unknown effort level.")?;
        if patch && fields.is_null() {
            continue;
        }
        for (key, value) in fields
            .as_object()
            .ok_or("Effort fields must be an object.")?
        {
            let valid = match key.as_str() {
                "lookups" | "steps" => value.as_u64().is_some_and(|n| (1..=50).contains(&n)),
                "changes" => value.as_u64().is_some_and(|n| (1..=40).contains(&n)),
                "commands" => value.as_u64().is_some_and(|n| (1..=20).contains(&n)),
                "checks" => value.as_u64().is_some_and(|n| n <= 2),
                "thinking" => value.as_str().and_then(valid_thinking).is_some(),
                "review" => value.is_boolean(),
                _ => false,
            };
            if !valid {
                return Err(format!("Invalid effort setting: {key}."));
            }
        }
    }
    let mut checked = JsonObject::new();
    for (level, fields) in levels {
        checked.insert(level.as_str(), JsonValue::from(fields.clone()));
    }
    Ok(checked)
}

pub fn patch_overrides(existing: Option<&JsonValue>, patch: &JsonObject) -> JsonObject {
    let mut levels = existing
        .and_then(JsonValue::as_object)
        .cloned()
        .unwrap_or_default();
    for (level, change) in patch.iter() {
        if let Some(fields) = change.as_object() {
            let mut current = levels
                .get(level)
                .and_then(JsonValue::as_object)
                .cloned()
                .unwrap_or_default();
            for (key, value) in fields.iter() {
                current.insert(key, value.clone());
            }
            levels.insert(level, current);
        } else {
            levels.remove(level);
        }
    }
    levels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h4_effort_override_removal_restores_inheritance() {
        let mut settings = Settings::default();
        settings.set(DEFAULT_KEY, "low");
        set_chat(&mut settings, Some("one"), Some(Effort::High));
        set_chat(&mut settings, None, Some(Effort::High));
        assert_eq!(Effort::for_chat(&settings, Some("one")), Effort::High);
        assert_eq!(Effort::for_chat(&settings, None), Effort::High);
        set_chat(&mut settings, Some("one"), None);
        set_chat(&mut settings, None, None);
        assert!(
            settings
                .get(CHATS_KEY)
                .unwrap()
                .as_object()
                .unwrap()
                .is_empty()
        );
        assert_eq!(Effort::for_chat(&settings, Some("one")), Effort::Low);
        assert_eq!(Effort::for_chat(&settings, None), Effort::Low);
        settings.set(DEFAULT_KEY, Effort::Medium.id());
        assert_eq!(Effort::for_chat(&settings, Some("one")), Effort::Medium);
        assert_eq!(Effort::for_chat(&settings, None), Effort::Medium);
    }
}
