//! The Skills settings page, independent of Tauri so it can be tested. Ported from LOCAL's
//! `server/routes/skills.js`: list, audit, switch, save, delete and CORE.md, with the same
//! checks, the same audit entries and the same plain-English errors. [`crate::skills::bridge`]
//! wraps each method in a command.
//!
//! Writes go only to `<data>/skills` (through [`SkillStore`]) and `settings.json`. Every change
//! is also written to the audit log. Changes apply from the next message: skills are re-read
//! for each reply.
//!
//! Beyond LOCAL (principle 10, every setting has a reset): `switch` also takes `{reset: true}`
//! (skills on, every skill and group on), and the list carries `defaults.core`, the original
//! CORE.md text the page offers to restore, and the folder the skills live in.

use crate::chat::service::check_model_name;
use crate::settings::service::{
    body_object, boolean, model_for_settings, only_keys, resolve_setup,
};
use crate::skills::session::{
    DEFAULT_CONTEXT, MAX_LOADS_PER_REPLY, PROMPT_HEADROOM, SKILL_SHARE, SkillAudit, SkillPrefs,
    build_index, is_turned_on, skill_prefs,
};
use crate::skills::store::{
    STARTER_CORE, SkillError, SkillInput, SkillStore, estimate_tokens, is_valid_name,
};
use observatory_chats::{JsonObject, JsonValue, Settings, SettingsStore};
use observatory_ollama::OllamaClient;
use serde_json::{Value, json};
use std::sync::Arc;

fn skill_error(e: SkillError) -> String {
    e.message
}

fn store_error(e: observatory_chats::ChatError) -> String {
    e.to_string()
}

/// LOCAL's route `nameOf`.
fn name_of(value: Option<&Value>, what: &str) -> Result<String, String> {
    match value.and_then(Value::as_str) {
        Some(v) if is_valid_name(v) => Ok(v.to_owned()),
        _ => Err(format!(
            "{what} must be 1 to 40 lowercase letters, numbers or dashes"
        )),
    }
}

/// Writes the skill switches back into the settings (LOCAL's `settings.skills`).
fn set_prefs(settings: &mut Settings, prefs: &SkillPrefs) {
    let list = |names: &[String]| {
        JsonValue::Array(names.iter().map(|n| JsonValue::from(n.as_str())).collect())
    };
    let mut o = JsonObject::new();
    o.insert("enabled", prefs.enabled);
    o.insert("off", list(&prefs.off));
    o.insert("offGroups", list(&prefs.off_groups));
    settings.set("skills", JsonValue::Object(o));
}

fn prefs_json(prefs: &SkillPrefs) -> Value {
    json!({ "enabled": prefs.enabled, "off": prefs.off, "offGroups": prefs.off_groups })
}

pub struct SkillsService {
    store: Arc<SkillStore>,
    audit: Arc<SkillAudit>,
    settings: Arc<SettingsStore>,
    /// The loopback client directly, not `InferenceProvider`: the Skills page only reads the
    /// current model's details (tool support, context size) to show what a reply would offer;
    /// it never runs inference. Replies go through the chat service's provider (D21).
    client: OllamaClient,
}

impl SkillsService {
    pub fn new(
        store: Arc<SkillStore>,
        audit: Arc<SkillAudit>,
        settings: Arc<SettingsStore>,
        client: OllamaClient,
    ) -> Self {
        Self {
            store,
            audit,
            settings,
            client,
        }
    }

    fn change(&self, entry: JsonObject) {
        let mut line = JsonObject::new();
        line.insert("kind", "change");
        for (k, v) in entry.iter() {
            line.insert(k, v.clone());
        }
        self.audit.write(&line);
    }

    fn public_settings(settings: &Settings) -> Value {
        crate::settings::service::public_with_refused(settings)
    }

    /// LOCAL's `GET /api/skills`: every skill with its switch and token cost, CORE.md, and what
    /// one message costs right now (CORE + list), against the skills budget.
    pub fn list(&self) -> Result<Value, String> {
        let settings = self.settings.get().map_err(store_error)?;
        let prefs = skill_prefs(&settings);
        let loaded = self.store.load().map_err(skill_error)?;
        // The current model decides whether load_skill is offered and how big the memory is.
        // Ollama not running: show the files anyway, with the default memory size.
        let (tool_support, context_limit) =
            model_for_settings(&settings, || self.client.list_models())
                .ok()
                .and_then(|model| {
                    check_model_name(&model).ok()?;
                    self.client.model_details(&model).ok()
                })
                .map(|details| {
                    let setup = resolve_setup(&settings, details);
                    (
                        setup.details.tools,
                        setup.context_limit.unwrap_or(DEFAULT_CONTEXT),
                    )
                })
                .unwrap_or((false, DEFAULT_CONTEXT));
        let on: Vec<_> = loaded
            .skills
            .iter()
            .filter(|s| is_turned_on(s, &prefs))
            .cloned()
            .collect();
        let index = if prefs.enabled {
            build_index(&on, tool_support)
        } else {
            String::new()
        };
        let core_tokens = match (&loaded.core, prefs.enabled) {
            (Some(c), true) => c.tokens,
            _ => 0,
        };
        let index_tokens = estimate_tokens(&index);
        Ok(json!({
            "enabled": prefs.enabled,
            "prefs": prefs_json(&prefs),
            "core": loaded.core.as_ref().map(|c| json!({ "text": c.text, "tokens": c.tokens, "words": c.words })),
            "skills": loaded.skills.iter().map(|s| json!({
                "name": s.name,
                "group": s.group,
                "description": s.description,
                "tokens": s.tokens,
                "text": s.text,
                "on": is_turned_on(s, &prefs),
            })).collect::<Vec<_>>(),
            "problems": loaded.problems.iter().map(|p| json!({ "path": p.path, "reason": p.reason })).collect::<Vec<_>>(),
            "perMessage": {
                "core": core_tokens,
                "index": index_tokens,
                "total": core_tokens + index_tokens,
                "indexText": index,
            },
            "limits": {
                "contextLimit": context_limit,
                "budget": (context_limit as f64 * SKILL_SHARE).floor() as u64,
                "share": SKILL_SHARE,
                "headroom": PROMPT_HEADROOM,
                "maxLoadsPerReply": MAX_LOADS_PER_REPLY,
                "loadSkillTool": tool_support,
                "estimate": "about 3.5 characters per token (cautious; checked against the real model)",
            },
            "defaults": { "core": STARTER_CORE.trim() },
            "folder": self.store.dir().display().to_string(),
        }))
    }

    /// LOCAL's `GET /api/skills/audit`: the newest 100 loads, refusals and changes.
    pub fn audit(&self) -> Value {
        json!({ "entries": self.audit.recent(100) })
    }

    /// LOCAL's `POST /api/skills/switch`: exactly one of `{enabled}`, `{skill:{name,on}}`,
    /// `{group:{name,on}}` (or Observatory's `{reset: true}`). Returns `{settings}`.
    pub fn switch(&self, body: &Value) -> Result<Value, String> {
        let body = body_object(body)?;
        only_keys(body, &["enabled", "skill", "group", "reset"])?;
        if body.len() != 1 {
            return Err("Send exactly one of: enabled, skill, group".to_owned());
        }
        // Checked first; applied to the settings as they are when written.
        type Apply = Box<dyn FnOnce(&mut SkillPrefs)>;
        let mut entry = JsonObject::new();
        let apply: Apply = if let Some(v) = body.get("reset") {
            if v != &Value::Bool(true) {
                return Err("reset must be true".to_owned());
            }
            entry.insert("action", "skill switches reset");
            Box::new(|p| {
                *p = SkillPrefs {
                    enabled: true,
                    off: Vec::new(),
                    off_groups: Vec::new(),
                }
            })
        } else if let Some(v) = body.get("enabled") {
            let enabled = boolean(v, "enabled")?;
            entry.insert(
                "action",
                if enabled {
                    "skills turned on"
                } else {
                    "skills turned off"
                },
            );
            Box::new(move |p| p.enabled = enabled)
        } else {
            let is_skill = body.contains_key("skill");
            let which = if is_skill { "skill" } else { "group" };
            let item = body
                .get(which)
                .and_then(Value::as_object)
                .ok_or_else(|| format!("{which} must be {{name, on}}"))?;
            only_keys(item, &["name", "on"])?;
            let what = if is_skill { "Skill name" } else { "Group name" };
            let name = name_of(item.get("name"), what)?;
            let on = boolean(item.get("on").unwrap_or(&Value::Null), "on")?;
            entry.insert(
                "action",
                format!("{which} turned {}", if on { "on" } else { "off" }),
            );
            entry.insert("skill", is_skill.then(|| name.clone()));
            entry.insert("group", (!is_skill).then(|| name.clone()));
            Box::new(move |p| {
                let list = if is_skill {
                    &mut p.off
                } else {
                    &mut p.off_groups
                };
                list.retain(|n| *n != name);
                if !on {
                    list.push(name);
                }
            })
        };
        let settings = self
            .settings
            .update(|s| {
                let mut prefs = skill_prefs(s);
                apply(&mut prefs);
                set_prefs(s, &prefs);
            })
            .map_err(store_error)?;
        self.change(entry);
        Ok(json!({ "settings": Self::public_settings(&settings) }))
    }

    /// Moves a renamed skill's off switch to its new name, or drops a deleted one's.
    fn move_off_switch(&self, from: &str, to: Option<&str>) -> Result<(), String> {
        self.settings
            .update(|s| {
                let mut prefs = skill_prefs(s);
                if prefs.off.iter().any(|n| n == from) {
                    prefs.off.retain(|n| n != from);
                    if let Some(to) = to {
                        prefs.off.push(to.to_owned());
                    }
                    set_prefs(s, &prefs);
                }
            })
            .map(|_| ())
            .map_err(store_error)
    }
    /// LOCAL's `POST /api/skills/save` `{name, group, description, body, originalName?}`: add
    /// or edit. A renamed skill keeps its on/off switch.
    pub fn save(&self, body: &Value) -> Result<Value, String> {
        let body = body_object(body)?;
        only_keys(
            body,
            &["name", "group", "description", "body", "originalName"],
        )?;
        let original_name = match body.get("originalName") {
            None | Some(Value::Null) => None,
            v => Some(name_of(v, "Original skill name")?),
        };
        let text = |key: &str| {
            body.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        // The store checks names, description and size, and writes only inside the folder.
        let skill = self
            .store
            .save(&SkillInput {
                name: text("name"),
                group: text("group"),
                description: text("description"),
                body: text("body"),
                original_name: original_name.clone(),
            })
            .map_err(skill_error)?;
        if let Some(original) = original_name.as_ref().filter(|o| **o != skill.name) {
            self.move_off_switch(original, Some(&skill.name))?;
        }
        let mut entry = JsonObject::new();
        let action = match &original_name {
            None => "skill added".to_owned(),
            Some(o) if *o == skill.name => "skill edited".to_owned(),
            Some(o) => format!("skill edited (was {o})"),
        };
        entry.insert("action", action);
        entry.insert("skill", skill.name.as_str());
        entry.insert("group", skill.group.as_str());
        entry.insert("tokens", skill.tokens);
        self.change(entry);
        Ok(json!({ "skill": {
            "name": skill.name,
            "group": skill.group,
            "description": skill.description,
            "tokens": skill.tokens,
        }}))
    }

    /// LOCAL's `POST /api/skills/delete` `{name, confirm}`: `confirm` must repeat the name.
    pub fn delete(&self, body: &Value) -> Result<Value, String> {
        let body = body_object(body)?;
        only_keys(body, &["name", "confirm"])?;
        let name = name_of(body.get("name"), "Skill name")?;
        if body.get("confirm").and_then(Value::as_str) != Some(name.as_str()) {
            return Err("Deleting needs confirm set to the skill name".to_owned());
        }
        let removed = self.store.remove(&name).map_err(skill_error)?;
        self.move_off_switch(&name, None)?;
        let mut entry = JsonObject::new();
        entry.insert("action", "skill deleted");
        entry.insert("skill", removed.name.as_str());
        entry.insert("group", removed.group.as_str());
        self.change(entry);
        Ok(json!({ "deleted": removed.name }))
    }

    /// LOCAL's `POST /api/skills/core` `{text}`: replaces CORE.md.
    pub fn core(&self, body: &Value) -> Result<Value, String> {
        let body = body_object(body)?;
        only_keys(body, &["text"])?;
        let text = body
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| "CORE.md text must be text".to_owned())?;
        let core = self.store.save_core(text).map_err(skill_error)?;
        let mut entry = JsonObject::new();
        entry.insert("action", "CORE.md edited");
        entry.insert("tokens", core.as_ref().map(|c| c.tokens));
        self.change(entry);
        Ok(
            json!({ "core": core.map(|c| json!({ "text": c.text, "tokens": c.tokens, "words": c.words })) }),
        )
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
