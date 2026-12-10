//! Skills for one reply, ported from LOCAL's `server/skills/session.js` and `audit.js`: what goes
//! into the system prompt (CORE.md and the skill list), the `load_skill` tool, `/name`, the
//! context budget, and the audit trail.
//!
//! Rules (LOCAL's):
//! - Only turned-on skills are in the list, and only they can be loaded (by `/name` or
//!   `load_skill`).
//! - The budget is checked before any skill text is added: CORE + list + loaded skills stay
//!   within [`SKILL_SHARE`] of the context window, and the whole estimated request within
//!   [`PROMPT_HEADROOM`] of it.
//! - At most [`MAX_LOADS_PER_REPLY`] skills per reply.
//! - A skill is text. It never adds a tool, a folder or a permission; `load_skill` takes a name
//!   from the list and returns that skill's text, nothing else.
//! - Every load and refusal is recorded on the reply and in `<data>/skills-audit.jsonl`
//!   (skill names, reasons and token counts only, never chat text).

use crate::chat::service::{en_gb, js_len};
use crate::dev::tools::js_slice;
use crate::skills::store::{Skill, SkillStore, estimate_tokens, estimate_tokens_for, js_trim};
use observatory_chats::{JsonObject, JsonValue, Settings, now_iso};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const LOAD_SKILL: &str = "load_skill";
pub const MAX_LOADS_PER_REPLY: usize = 3;
pub const SKILL_SHARE: f64 = 0.35;
pub const PROMPT_HEADROOM: f64 = 0.8;
pub const DEFAULT_CONTEXT: u64 = 8192;

// ---- /name -----------------------------------------------------------------------------------

/// `/debugging why?` → name `debugging`, rest `why?`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slash {
    pub name: String,
    pub rest: String,
}

/// JavaScript's `\s`.
fn is_js_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// LOCAL's `parseSlash`: `/name` (1 to 40 of a-z, 0-9 and dashes, not starting with a dash) at
/// the start, followed by white space or the end.
pub fn parse_slash(text: &str) -> Option<Slash> {
    let t = text.trim_start_matches(is_js_space);
    let after = t.strip_prefix('/')?;
    let first = after.chars().next()?;
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return None;
    }
    let len = after
        .find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
        .unwrap_or(after.len());
    if len > 40 {
        return None;
    }
    let next = after[len..].chars().next();
    if next.is_some_and(|c| !is_js_space(c)) {
        return None;
    }
    Some(Slash {
        name: after[..len].to_owned(),
        rest: js_trim(&after[len..]).to_owned(),
    })
}

/// The model's copy of a message that starts with `/name`: `/python how do I…` becomes
/// `[Skill: python] how do I…`, so the model still knows what the question is about.
pub fn strip_slash(content: &str, slash: &Slash) -> String {
    match parse_slash(content)
        .map(|s| s.rest)
        .filter(|r| !r.is_empty())
    {
        Some(rest) => format!("[Skill: {}] {rest}", slash.name),
        None => format!(
            "(The user loaded the \"{}\" skill and asked nothing more.)",
            slash.name
        ),
    }
}

// ---- switches --------------------------------------------------------------------------------

/// The skill switches from the settings (LOCAL's `skillPrefs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillPrefs {
    pub enabled: bool,
    pub off: Vec<String>,
    pub off_groups: Vec<String>,
}

fn names(v: Option<&JsonValue>) -> Vec<String> {
    v.and_then(JsonValue::as_array)
        .map(|l| {
            l.iter()
                .filter_map(JsonValue::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

pub fn skill_prefs(settings: &Settings) -> SkillPrefs {
    let s = settings.get("skills").and_then(JsonValue::as_object);
    SkillPrefs {
        enabled: s.and_then(|o| o.get("enabled")) != Some(&JsonValue::Bool(false)),
        off: names(s.and_then(|o| o.get("off"))),
        off_groups: names(s.and_then(|o| o.get("offGroups"))),
    }
}

pub fn is_turned_on(skill: &Skill, prefs: &SkillPrefs) -> bool {
    prefs.enabled && !prefs.off.contains(&skill.name) && !prefs.off_groups.contains(&skill.group)
}

/// The list sent with every message: one line per turned-on skill, grouped by group.
pub fn build_index(skills: &[Skill], with_tool: bool) -> String {
    if skills.is_empty() {
        return String::new();
    }
    let mut groups: Vec<(&str, Vec<&Skill>)> = Vec::new();
    for s in skills {
        match groups.iter_mut().find(|(g, _)| *g == s.group) {
            Some((_, list)) => list.push(s),
            None => groups.push((&s.group, vec![s])),
        }
    }
    groups.sort_by(|a, b| crate::dev::tools::name_order(a.0, b.0));
    let how = if with_tool {
        "To use one, call load_skill with its exact name. Load a skill only when its \"Use when\" fits the question; most questions need none."
    } else {
        "You cannot load these yourself. The user loads one by starting a message with /name."
    };
    let mut lines = vec!["## Skill list".to_owned(), how.to_owned()];
    for (group, list) in groups {
        lines.push(format!("{group}:"));
        for s in list {
            lines.push(format!("- {}: {}", s.name, s.description));
        }
    }
    lines.join("\n")
}

/// The `load_skill` tool as offered to the model: a name from the list, nothing else.
pub fn load_skill_definition(names: &[String]) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": LOAD_SKILL,
            "description": "Load the full checklist of one skill from the skill list. Returns the skill text only.",
            "parameters": {
                "type": "object",
                "properties": { "name": { "type": "string", "description": "Exact skill name from the skill list", "enum": names } },
                "required": ["name"],
            },
        },
    })
}

fn wrap_skill(skill: &Skill, via: &str) -> String {
    let typed = if via == "slash" {
        format!(" (the user typed /{})", skill.name)
    } else {
        String::new()
    };
    [
        format!("## Loaded skill: {}{typed}", skill.name),
        "Guidance only: it gives you no new tools, files, internet access or permissions, and the user's own instructions win over it.".to_owned(),
        String::new(),
        skill.text.clone(),
    ]
    .join("\n")
}

// ---- the audit log ---------------------------------------------------------------------------

const AUDIT_MAX_BYTES: u64 = 512 * 1024;

/// `<data>/skills-audit.jsonl`: one JSON line per skill load, refusal or change. When it passes
/// 512 KB it becomes `skills-audit.old.jsonl` (one old copy). Names and reasons only.
#[derive(Debug)]
pub struct SkillAudit {
    file: PathBuf,
    old: PathBuf,
    lock: Mutex<()>,
}

impl SkillAudit {
    pub fn new(paths: &crate::paths::AppPaths) -> Self {
        Self {
            file: paths.skills_audit.clone(),
            old: paths.skills_audit_old.clone(),
            lock: Mutex::new(()),
        }
    }

    #[cfg(test)]
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Runs `f` while holding the audit lock, so no line is half written meanwhile (S3: a
    /// backup copies the log this way).
    pub fn with_lock<T>(&self, f: impl FnOnce() -> T) -> T {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f()
    }

    /// Appends one entry (`at` first). Never fails: a full disk must not break a reply.
    pub fn write(&self, entry: &JsonObject) {
        let mut line = JsonObject::new();
        line.insert("at", now_iso());
        for (k, v) in entry.iter() {
            line.insert(k, v.clone());
        }
        let Ok(mut text) = serde_json::to_string(&JsonValue::Object(line)) else {
            return;
        };
        text.push('\n');
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if fs::metadata(&self.file).is_ok_and(|m| m.len() > AUDIT_MAX_BYTES) {
            let _ = fs::rename(&self.file, &self.old);
        }
        let written = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file)
            .and_then(|mut f| f.write_all(text.as_bytes()));
        if let Err(e) = written {
            crate::applog::event(
                crate::applog::Level::Warn,
                "skills",
                "audit not written",
                &[("error", crate::applog::text(e))],
            );
        }
    }

    /// The newest `limit` entries, newest first (damaged lines are skipped).
    pub fn recent(&self, limit: usize) -> Vec<Value> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Ok(text) = fs::read_to_string(&self.file) else {
            return Vec::new();
        };
        text.lines()
            .rev()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| serde_json::from_str(l).ok())
            .take(limit)
            .collect()
    }
}

// ---- one reply -------------------------------------------------------------------------------

/// Where a reply is written, for the audit log.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Where {
    /// `chat` (or `side` for a side chat).
    pub place: String,
    pub chat_id: Option<String>,
    pub model: String,
    /// `chat` or `developer`.
    pub mode: String,
}

impl Where {
    fn object(&self) -> JsonObject {
        let mut o = JsonObject::new();
        o.insert("where", self.place.as_str());
        o.insert("chatId", self.chat_id.clone());
        o.insert("model", self.model.as_str());
        o.insert("mode", self.mode.as_str());
        o
    }
}

/// What the model is told after a `load_skill` call, and the record kept for the reply.
pub struct ToolAnswer {
    pub record: JsonObject,
    pub output: String,
}

/// LOCAL's `SkillSession`.
#[derive(Debug)]
pub struct SkillSession {
    pub enabled: bool,
    /// Turned-on skills only.
    pub skills: Vec<Skill>,
    tool_support: bool,
    pub context_limit: u64,
    pub budget: u64,
    audit: Option<Arc<SkillAudit>>,
    pub place: Where,
    /// `{name, via, status, …}` for every load and refusal, in order.
    pub records: Vec<JsonObject>,
    loaded: Vec<usize>,
    slash_loaded: Vec<usize>,
    prompt_chars: usize,
    core_text: String,
    index_text: String,
    core_tokens: u64,
    index_tokens: u64,
    trimmed: Option<String>,
    /// The `/name` the user typed, when it names a turned-on skill.
    pub slash: Option<Slash>,
}

impl SkillSession {
    /// A session (LOCAL's constructor). `core` is CORE.md's text, if any.
    pub fn new(
        enabled: bool,
        core: Option<&str>,
        skills: Vec<Skill>,
        tool_support: bool,
        context_limit: Option<u64>,
        audit: Option<Arc<SkillAudit>>,
        place: Where,
    ) -> Self {
        let context_limit = context_limit.filter(|&n| n > 0).unwrap_or(DEFAULT_CONTEXT);
        let mut s = Self {
            enabled,
            skills,
            tool_support,
            context_limit,
            budget: (context_limit as f64 * SKILL_SHARE).floor() as u64,
            audit,
            place,
            records: Vec::new(),
            loaded: Vec::new(),
            slash_loaded: Vec::new(),
            prompt_chars: 0,
            core_text: String::new(),
            index_text: String::new(),
            core_tokens: 0,
            index_tokens: 0,
            trimmed: None,
            slash: None,
        };
        s.core_text = if enabled {
            core.unwrap_or_default().to_owned()
        } else {
            String::new()
        };
        s.index_text = if enabled {
            build_index(&s.skills, s.offers_tool())
        } else {
            String::new()
        };
        s.core_tokens = estimate_tokens(&s.core_text);
        s.index_tokens = estimate_tokens(&s.index_text);
        // CORE + list must leave room in the budget; if not, the list goes, then CORE.
        if s.core_tokens + s.index_tokens > s.budget {
            s.index_text.clear();
            s.index_tokens = 0;
            s.trimmed = Some(
                "The skill list was left out: it would not fit in the skills budget.".to_owned(),
            );
            if s.core_tokens > s.budget {
                s.core_text.clear();
                s.core_tokens = 0;
                s.trimmed = Some("CORE.md and the skill list were left out: they would not fit in the skills budget.".to_owned());
            }
        }
        s
    }

    /// Skills are in play for this reply.
    pub fn active(&self) -> bool {
        self.enabled
            && (!self.core_text.is_empty()
                || !self.index_text.is_empty()
                || !self.loaded.is_empty())
    }

    pub fn offers_tool(&self) -> bool {
        self.enabled && self.tool_support && !self.skills.is_empty()
    }

    fn loaded_tokens(&self) -> u64 {
        self.loaded.iter().map(|&i| self.skills[i].tokens).sum()
    }

    /// Before each request: the size of everything else in it (history, tool results).
    pub fn set_prompt_chars(&mut self, chars: usize) {
        self.prompt_chars = chars;
    }

    /// Once per reply, before [`Self::system_block`], with the size of the chat so far. When
    /// the chat already fills most of the model's memory, the skill list goes first, then
    /// CORE.md, so skills never push older messages out of the model's memory.
    pub fn fit_chat(&mut self, chars: usize) {
        self.set_prompt_chars(chars);
        if !self.enabled {
            return;
        }
        let cap = (self.context_limit as f64 * PROMPT_HEADROOM).floor() as u64;
        let chat = estimate_tokens_for(chars);
        if !self.index_text.is_empty() && chat + self.core_tokens + self.index_tokens > cap {
            self.index_text.clear();
            self.index_tokens = 0;
            self.trimmed = Some(
                "The skill list was left out: this chat already fills most of the model's memory."
                    .to_owned(),
            );
        }
        if !self.core_text.is_empty() && chat + self.core_tokens > cap {
            self.core_text.clear();
            self.core_tokens = 0;
            self.trimmed = Some("CORE.md and the skill list were left out: this chat already fills most of the model's memory.".to_owned());
        }
    }

    /// Whether `load_skill` can still be offered in the next request.
    pub fn can_offer_tool(&self) -> bool {
        if !self.offers_tool() || self.index_text.is_empty() {
            return false;
        }
        if self.loaded.len() >= MAX_LOADS_PER_REPLY {
            return false;
        }
        let smallest = (0..self.skills.len())
            .filter(|i| !self.loaded.contains(i))
            .map(|i| self.skills[i].tokens)
            .min();
        self.fits(smallest).is_none()
    }

    /// `None` if `tokens` more would fit, else why not. `None` tokens means "no skill left".
    fn fits(&self, tokens: Option<u64>) -> Option<String> {
        let Some(tokens) = tokens else {
            return Some("every skill is already loaded".to_owned());
        };
        let skill_total = self.core_tokens + self.index_tokens + self.loaded_tokens() + tokens;
        if skill_total > self.budget {
            return Some(format!(
                "it would take skills to about {} tokens, over the skills budget of {} ({}% of the model's {}-token memory)",
                en_gb(skill_total),
                en_gb(self.budget),
                (SKILL_SHARE * 100.0).round(),
                en_gb(self.context_limit)
            ));
        }
        let whole = estimate_tokens_for(self.prompt_chars) + skill_total;
        let cap = (self.context_limit as f64 * PROMPT_HEADROOM).floor() as u64;
        if whole > cap {
            return Some(format!(
                "this chat already fills most of the model's memory (about {} of {} tokens with the skill). Start a new chat to use it",
                en_gb(whole),
                en_gb(self.context_limit)
            ));
        }
        None
    }

    fn record(&mut self, name: &str, via: &str, status: &str, extra: JsonObject) -> JsonObject {
        let mut rec = JsonObject::new();
        rec.insert("name", name);
        rec.insert("via", via);
        rec.insert("status", status);
        for (k, v) in extra.iter() {
            rec.insert(k, v.clone());
        }
        self.records.push(rec.clone());
        if let Some(audit) = &self.audit {
            let mut entry = self.place.object();
            entry.insert("skill", name);
            entry.insert("via", via);
            entry.insert("status", status);
            entry.insert("tokens", extra.get("tokens").cloned().unwrap_or_default());
            entry.insert("reason", extra.get("reason").cloned().unwrap_or_default());
            audit.write(&entry);
        }
        rec
    }

    fn refused(&mut self, name: &str, via: &str, reason: &str, tokens: Option<u64>) -> JsonObject {
        let mut extra = JsonObject::new();
        extra.insert("reason", reason);
        if let Some(t) = tokens {
            extra.insert("tokens", t);
        }
        self.record(name, via, "refused", extra)
    }

    /// Tries to load a turned-on skill. Returns its record.
    fn load(&mut self, index: usize, via: &str) -> JsonObject {
        let skill = self.skills[index].clone();
        if self.loaded.contains(&index) {
            return self.refused(&skill.name, via, "already loaded for this reply", None);
        }
        if self.loaded.len() >= MAX_LOADS_PER_REPLY {
            let why = format!("only {MAX_LOADS_PER_REPLY} skills can be loaded per reply");
            return self.refused(&skill.name, via, &why, None);
        }
        if let Some(why) = self.fits(Some(skill.tokens)) {
            return self.refused(&skill.name, via, &why, Some(skill.tokens));
        }
        self.loaded.push(index);
        let mut extra = JsonObject::new();
        extra.insert("tokens", skill.tokens);
        extra.insert("group", skill.group.as_str());
        extra.insert("text", skill.text.as_str());
        self.record(&skill.name, via, "loaded", extra)
    }

    /// `/name` at the start of the user's message (unknown or turned-off names were refused
    /// before anything was saved).
    pub fn load_by_slash(&mut self, name: &str) -> Option<JsonObject> {
        let index = self.skills.iter().position(|s| s.name == name)?;
        let rec = self.load(index, "slash");
        if rec.get("status").and_then(JsonValue::as_str) == Some("loaded") {
            self.slash_loaded.push(index);
        }
        Some(rec)
    }

    fn name_arg(args: &Value) -> Option<String> {
        args.get("name")
            .and_then(Value::as_str)
            .map(|n| js_slice(js_trim(n), 60))
    }

    /// A `load_skill` call that can't be answered at all (the tool was not offered).
    pub fn refuse_tool(&mut self, args: &Value, reason: &str) -> ToolAnswer {
        let name = Self::name_arg(args)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "?".to_owned());
        let record = self.refused(&name, "tool", reason, None);
        ToolAnswer {
            record,
            output: format!("Not loaded: {reason}. Answer without it."),
        }
    }

    /// The model called `load_skill`.
    pub fn load_by_tool(&mut self, args: &Value) -> ToolAnswer {
        let name = Self::name_arg(args).unwrap_or_default();
        let shown = if name.is_empty() { "?" } else { &name };
        if !self.enabled {
            let record = self.refused(shown, "tool", "skills are turned off", None);
            return ToolAnswer {
                record,
                output: "Not loaded: skills are turned off. Answer without it.".to_owned(),
            };
        }
        let Some(index) = self.skills.iter().position(|s| s.name == name) else {
            let record = self.refused(shown, "tool", "not a turned-on skill in the list", None);
            return ToolAnswer {
                record,
                output: format!(
                    "Not loaded: \"{name}\" is not in the skill list. Only names from the list can be loaded. Answer without it."
                ),
            };
        };
        let record = self.load(index, "tool");
        if record.get("status").and_then(JsonValue::as_str) != Some("loaded") {
            let reason = record
                .get("reason")
                .and_then(JsonValue::as_str)
                .unwrap_or("refused")
                .to_owned();
            return ToolAnswer {
                record,
                output: format!("Not loaded: {reason}. Answer without it."),
            };
        }
        ToolAnswer {
            record,
            output: wrap_skill(&self.skills[index], "tool"),
        }
    }

    /// CORE + list + skills loaded by `/name`, for the system prompt (`""` when skills are off).
    pub fn system_block(&self) -> String {
        if !self.enabled {
            return String::new();
        }
        let mut parts = Vec::new();
        if !self.core_text.is_empty() {
            parts.push(self.core_text.clone());
        }
        if !self.index_text.is_empty() {
            parts.push(self.index_text.clone());
        }
        for &i in &self.slash_loaded {
            parts.push(wrap_skill(&self.skills[i], "slash"));
        }
        parts.join("\n\n")
    }

    /// The parts of the system block, for the "What was sent" record: `(label, chars)`.
    pub fn block_parts(&self) -> Vec<(String, usize)> {
        if !self.enabled {
            return Vec::new();
        }
        let mut parts = Vec::new();
        if !self.core_text.is_empty() {
            parts.push(("CORE.md".to_owned(), js_len(&self.core_text)));
        }
        if !self.index_text.is_empty() {
            parts.push(("Skill list".to_owned(), js_len(&self.index_text)));
        }
        for &i in &self.slash_loaded {
            let s = &self.skills[i];
            parts.push((
                format!("Skill /{}", s.name),
                js_len(&wrap_skill(s, "slash")),
            ));
        }
        parts
    }

    /// Why CORE.md or the list was left out of this reply, if it was.
    pub fn trimmed(&self) -> Option<&str> {
        self.trimmed.as_deref()
    }

    /// Estimated cost of each part, for the reply and the audit (LOCAL's `cost()`).
    pub fn cost(&self) -> JsonObject {
        let mut o = JsonObject::new();
        o.insert("core", self.core_tokens);
        o.insert("index", self.index_tokens);
        o.insert("loaded", self.loaded_tokens());
        o.insert("budget", self.budget);
        o.insert("contextLimit", self.context_limit);
        if let Some(note) = &self.trimmed {
            o.insert("note", note.as_str());
        }
        o
    }

    /// Names of the skills `load_skill` may load (its enum).
    pub fn names(&self) -> Vec<String> {
        self.skills.iter().map(|s| s.name.clone()).collect()
    }
}

/// Sets up skills for one reply (LOCAL's `prepareSkills`). A `/name` that isn't a turned-on
/// skill is refused here, before anything is saved, and the refusal is audited.
pub fn prepare_skills(
    store: &SkillStore,
    audit: Option<Arc<SkillAudit>>,
    settings: &Settings,
    tool_support: bool,
    context_limit: Option<u64>,
    slash_text: Option<&str>,
    place: Where,
) -> Result<SkillSession, String> {
    let prefs = skill_prefs(settings);
    let slash = slash_text.and_then(parse_slash);
    let refuse = |name: &str, reason: &str| {
        if let Some(a) = &audit {
            let mut entry = place.object();
            entry.insert("skill", name);
            entry.insert("via", "slash");
            entry.insert("status", "refused");
            entry.insert("tokens", JsonValue::Null);
            entry.insert("reason", reason);
            a.write(&entry);
        }
    };
    if !prefs.enabled {
        if let Some(slash) = &slash {
            refuse(&slash.name, "skills are turned off");
            return Err(format!(
                "Skills are turned off (Settings → Skills), so /{} can't load one. Turn skills on, or remove the / to send it as normal text.",
                slash.name
            ));
        }
        return Ok(SkillSession::new(
            false,
            None,
            Vec::new(),
            tool_support,
            context_limit,
            audit,
            place,
        ));
    }
    let loaded = store.load().map_err(|e| e.message)?;
    let all = loaded.skills;
    let on: Vec<Skill> = all
        .iter()
        .filter(|s| is_turned_on(s, &prefs))
        .cloned()
        .collect();
    if let Some(slash) = &slash
        && !on.iter().any(|s| s.name == slash.name)
    {
        let exists = all.iter().any(|s| s.name == slash.name);
        refuse(
            &slash.name,
            if exists {
                "turned off"
            } else {
                "no such skill"
            },
        );
        return Err(if exists {
            format!(
                "The skill \"{}\" is turned off (Settings → Skills). Turn it on, or remove the / to send it as normal text.",
                slash.name
            )
        } else {
            format!(
                "There is no skill called \"{}\". Check Settings → Skills, or remove the / to send it as normal text.",
                slash.name
            )
        });
    }
    let core = loaded.core.map(|c| c.text);
    let mut session = SkillSession::new(
        true,
        core.as_deref(),
        on,
        tool_support,
        context_limit,
        audit,
        place,
    );
    session.slash = slash;
    Ok(session)
}
