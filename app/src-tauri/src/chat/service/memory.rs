//! H7: memory in a chat. Which notes a reply uses (chosen once, before the first request, and
//! sent in their own user-role message right after the newest question, so the system message
//! and the earlier conversation stay the same from turn to turn), and the `remember` tool,
//! which only ever proposes: every note waits on a card. See
//! `docs/architecture/2026-12-24-project-memory.md`.

use super::checks::{check_chat_id, store_error};
use super::extras::{export_name, free_path};
use super::knowledge::{add_part, room, room_now};
use super::turn::{TurnRun, record_json};
use super::{ChatService, NOT_FOUND, Sink, ask, js_len};
use crate::chat::context;
use crate::chat::request_record;
use crate::chat::tool_permissions::REMEMBER_TOOL;
use crate::data::picker::{Purpose, check_chosen, title_for};
use crate::dev::policy::usable_folders;
use crate::dev::tools::js_slice;
use crate::knowledge::search::Room;
use crate::memory::store::{Origin, Source};
use crate::memory::{MemoryService, Scope, select, service as notes, settings, text};
use crate::permissions::engine::{Verdict, verdict_json};
use crate::permissions::model::{Capability, Decision, ProfileId};
use crate::settings::service::Setup;
use observatory_chats::{
    Chat, JsonObject, JsonValue, Message, is_valid_message_id, new_message_id, now_iso,
    write_atomic,
};
use observatory_ollama::{CancelToken, ContextLimits, Delivery};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// Cards one reply may show, whatever the answers are.
pub(super) const MAX_PROPOSALS: usize = 2;
/// Text shorter than this is not looked for in what was read (a match would say little).
const COPIED_MIN: usize = 24;

const DENIED: &str =
    "Refused: the user did not want this saved. Don't propose it again; carry on with your answer.";
const TIMED_OUT: &str = "Refused: nobody approved this note within 5 minutes, so it was not saved.";
const STOPPED: &str = "Refused: the reply was stopped while this note waited, so it was not saved.";
const REVOKED: &str =
    "Refused: proposing notes was switched off while this one waited, so it was not saved.";

/// The tool, offered only when the model may propose notes.
pub(super) fn definition() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": REMEMBER_TOOL,
            "description": "Propose a short note for future chats in this project. The user reads the exact text and decides. Only for a lasting fact, decision or preference; never for secrets or what the files already say.",
            "parameters": {
                "type": "object",
                "properties": {
                    "title": {"type": "string", "description": "A few words"},
                    "body": {"type": "string", "description": "One to three plain sentences"}
                },
                "required": ["title", "body"]
            }
        }
    })
}

/// A note from the page. No `id`: a new one.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NoteInput {
    pub scope: String,
    #[serde(default)]
    pub id: Option<String>,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub pinned: bool,
    /// The reply it was made from ("Remember this").
    #[serde(default)]
    pub chat_id: Option<String>,
    #[serde(default)]
    pub message_id: Option<String>,
}

/// What one proposal came to.
pub(super) struct Proposal {
    pub id: String,
    pub verdict: Verdict,
    pub answer: Option<&'static str>,
    pub lookup: JsonObject,
    pub result: Value,
    /// What the model is told.
    pub model: String,
    /// A card was shown, so it counts.
    pub asked: bool,
}

// ---- where a text came from ---------------------------------------------------------------

fn add_word(out: &mut Vec<String>, what: impl Into<String>) {
    let what = what.into();
    if !out.contains(&what) {
        out.push(what);
    }
}

fn text_of(o: &JsonObject, key: &str) -> Option<String> {
    o.get(key).and_then(JsonValue::as_str).map(str::to_owned)
}

/// What a reply's steps put in front of the model, in plain words.
fn read_by_steps(steps: &[JsonValue], out: &mut Vec<String>) {
    for step in steps.iter().filter_map(JsonValue::as_object) {
        if let Some(plugin) = step.get("plugin").and_then(JsonValue::as_object) {
            if plugin.get("outcome").is_some() {
                let name = text_of(plugin, "server").unwrap_or_else(|| "(unnamed)".to_owned());
                add_word(out, format!("the plug-in {name}"));
            }
        } else if step.get("command").is_some() {
            add_word(out, "command output");
        } else if step.get("ok").and_then(JsonValue::as_bool) == Some(true)
            && text_of(step, "tool")
                .is_some_and(|t| crate::dev::tools::TOOL_NAMES.contains(&t.as_str()))
        {
            add_word(out, "files in the workspace");
        }
    }
}

/// The skills whose text the model was given, by `/name` or by its own choice.
fn read_by_skills<'a>(records: impl Iterator<Item = &'a JsonObject>, out: &mut Vec<String>) {
    for record in records {
        if text_of(record, "status").as_deref() == Some("loaded") {
            let name = text_of(record, "name").unwrap_or_else(|| "(unnamed)".to_owned());
            add_word(out, format!("the skill {name}"));
        }
    }
}

/// What went with a question by itself.
fn read_with_question(
    knowledge: Option<&Value>,
    memory: Option<&Value>,
    workspace: bool,
    out: &mut Vec<String>,
) {
    let any = |part: Option<&Value>, key: &str| {
        part.and_then(|p| p[key].as_array())
            .is_some_and(|list| !list.is_empty())
    };
    if any(knowledge, "passages") {
        add_word(out, "knowledge passages");
    }
    if any(memory, "memories") {
        add_word(out, "saved notes");
    }
    if workspace {
        add_word(out, "files in the workspace");
    }
}

/// Everything in one saved message that is not my own words.
fn read_in(message: &Message) -> Vec<String> {
    let mut out = Vec::new();
    if !message.attachments().is_empty() {
        add_word(&mut out, "attached files");
    }
    if super::workflow_of(message).is_some() {
        add_word(&mut out, "text from a workflow");
    }
    if let Some(record) = message.get("request").map(JsonValue::to_serde_json) {
        read_with_question(
            record.get("knowledge"),
            record.get("memory"),
            record.pointer("/workspaceContext/message").is_some()
                || record.get("workspaceContextSent").is_some(),
            &mut out,
        );
    }
    if let Some(skills) = message.get("skills").and_then(JsonValue::as_array) {
        read_by_skills(skills.iter().filter_map(JsonValue::as_object), &mut out);
    }
    if let Some(steps) = message.get("lookups").and_then(JsonValue::as_array) {
        read_by_steps(steps, &mut out);
    }
    out
}

/// What the running reply has read, and what earlier messages of the chat had.
fn read_before(run: &TurnRun, chat: &Chat, steps: &[JsonValue]) -> (Vec<String>, Vec<String>) {
    let messages = chat.messages();
    let question = messages.iter().rposition(|m| m.role() == "user");
    let mut reply = question.map_or_else(Vec::new, |i| read_in(&messages[i]));
    read_with_question(
        run.record.knowledge.as_ref(),
        run.record.memory.as_ref(),
        run.context_message.is_some(),
        &mut reply,
    );
    read_by_skills(run.skills.records.iter(), &mut reply);
    read_by_steps(steps, &mut reply);
    let mut earlier = Vec::new();
    for message in &messages[..question.unwrap_or(0)] {
        for what in read_in(message) {
            if !reply.contains(&what) {
                add_word(&mut earlier, what);
            }
        }
    }
    (reply, earlier)
}

/// Where the note's text stands word for word in what this reply read, if it does.
fn copied_from(body: &str, steps: &[JsonValue], sent: &[(String, String)]) -> Option<String> {
    let plain = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let wanted = plain(body);
    if js_len(&wanted) < COPIED_MIN {
        return None;
    }
    let in_steps = steps
        .iter()
        .rev()
        .filter_map(JsonValue::as_object)
        .find_map(|step| {
            let tool = text_of(step, "tool")?;
            if tool == REMEMBER_TOOL || !plain(&text_of(step, "output")?).contains(&wanted) {
                return None;
            }
            let plugin = step
                .get("plugin")
                .and_then(JsonValue::as_object)
                .and_then(|p| text_of(p, "server"))
                .map(|name| format!("a result from the plug-in {name}"));
            plugin.or_else(|| text_of(step, "path")).or(Some(tool))
        });
    in_steps.or_else(|| {
        sent.iter()
            .find(|(_, text)| plain(text).contains(&wanted))
            .map(|(from, _)| from.clone())
    })
}

impl ChatService {
    /// The saved notes, for the Library and the backup (one store, one lock).
    pub fn memory(&self) -> Arc<MemoryService> {
        Arc::clone(&self.memory)
    }

    // ---- a reply -----------------------------------------------------------------------

    /// Whose notes this reply may use, and whether the model may propose one. A Chat Only chat
    /// has no project. Nothing for a model on another computer.
    pub(super) fn set_memory(&self, setup: &mut Setup, profile: ProfileId) {
        let on = settings::read(&setup.settings);
        let folders: &[String] = if profile.grants_capability(Capability::Read) {
            &setup.folders
        } else {
            &[]
        };
        let scopes = notes::scopes(&on, folders);
        if setup.destination().remote {
            setup.memory_withheld = !scopes.is_empty();
            return;
        }
        // The first folder of the chat is the project a proposal is for.
        setup.remember = (on.propose && setup.developer)
            .then(|| scopes.iter().find(|s| !s.is_about()).cloned())
            .flatten();
        setup.memory = scopes;
    }

    /// Adds the most the notes may cost to the meter's estimate.
    pub(super) fn add_memory_to_estimate(
        &self,
        estimate: &mut Value,
        setup: &Setup,
        limits: ContextLimits,
    ) {
        if setup.memory.is_empty() {
            return;
        }
        let wanted = settings::read(&setup.settings).answer_tokens;
        add_part(
            estimate,
            setup,
            limits,
            self.policy,
            "memory",
            |before, per| match self.memory.size(&setup.memory, per) {
                0 => 0,
                all => (all + select::frame_size()).min(room(setup, wanted, before, per)),
            },
        );
    }

    fn memory_room(run: &TurnRun, question: &str, per_token: f64) -> Room {
        let wanted = settings::read(&run.setup.settings).answer_tokens;
        room_now(run, wanted, question, per_token, 0)
    }

    /// Finds the notes for the newest question, on the reply's own thread.
    pub(super) fn add_memory(&self, run: &mut TurnRun, chat: &Chat, cancel: &CancelToken) {
        if run.setup.memory_withheld {
            // Said under the first such reply in a row; "What was sent" always says it.
            let said = chat
                .messages()
                .iter()
                .rfind(|m| m.role() == "assistant")
                .and_then(|m| m.get("request"))
                .map(JsonValue::to_serde_json)
                .is_some_and(|r| r["memory"]["note"] == notes::REMOTE);
            run.record.memory = Some(notes::unused(notes::REMOTE, said));
            return;
        }
        if run.setup.memory.is_empty() || run.setup.destination().remote {
            return;
        }
        let mut questions = chat.messages().iter().rev().filter(|m| m.role() == "user");
        let question = questions.next().map_or("", |m| m.content());
        let previous = questions.next().map(|m| m.content());
        let per_token = context::calibration(chat).chars_per_token;
        let found = self.memory.retrieve(
            &run.setup.memory,
            question,
            previous,
            Self::memory_room(run, question, per_token),
            &run.setup.settings,
            cancel,
        );
        run.memory_message = found.message;
        run.record.memory = Some(found.record);
    }

    /// After older messages were summarised (or the context changed): looks again when there
    /// is now at least twice the room there was.
    pub(super) fn refresh_memory(&self, run: &mut TurnRun, chat: &Chat, cancel: &CancelToken) {
        let had = run
            .record
            .memory
            .as_ref()
            .and_then(|m| m["budget"].as_u64());
        let Some(had) = had else {
            return;
        };
        let per_token = context::calibration(chat).chars_per_token;
        let question = chat.messages().iter().rfind(|m| m.role() == "user");
        let now = Self::memory_room(run, question.map_or("", |m| m.content()), per_token).chars;
        if now > 0 && now as u64 >= had.saturating_mul(2) {
            self.add_memory(run, chat, cancel);
        }
    }

    /// The record says what was sent, and only a note that was sent counts as used.
    pub(super) fn settle_memory(&self, run: &mut TurnRun) {
        let Some(record) = &mut run.record.memory else {
            return;
        };
        let Some(used) = record["memories"].as_array().filter(|m| !m.is_empty()) else {
            return;
        };
        if run.record.delivery == Delivery::NotSent {
            *record = json!({
                "scopes": record["scopes"], "budget": record["budget"], "memories": [],
                "note": "The request was not sent, so no notes were used.", "quiet": true,
            });
        } else {
            self.memory.note_use(used, &run.chat_id, &run.assistant_id);
        }
    }

    /// One call to `remember`: checked, shown on a card with its exact text, and saved only
    /// when I say so. `used`: the cards this reply has shown.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn remember_call(
        &self,
        run: &TurnRun,
        chat: &Chat,
        args: &Value,
        offered: bool,
        used: usize,
        steps: &[JsonValue],
        cancel: &CancelToken,
        sink: &mut Sink,
    ) -> Proposal {
        let id = new_message_id();
        let mut lookup = JsonObject::new();
        lookup.insert("id", id.as_str());
        lookup.insert("tool", REMEMBER_TOOL);
        lookup.insert("args", JsonValue::from(args.clone()));
        lookup.insert("at", now_iso());

        let decide = || {
            self.decide(
                run,
                REMEMBER_TOOL,
                args,
                offered,
                used,
                MAX_PROPOSALS,
                false,
                &[],
            )
        };
        let mut verdict = decide();
        let mut answer = None;
        let mut asked = false;
        let mut about = Value::Null;
        let field = |key: &str| args[key].as_str().unwrap_or_default();
        let deny = |verdict: &mut Verdict, reason: &str| {
            verdict.decision = Decision::Deny;
            reason.clone_into(&mut verdict.reason);
        };
        // The text for the model, and whether the note was saved.
        let (text, saved) = 'done: {
            let scope = run.setup.remember.as_ref();
            let Some(scope) = scope.filter(|_| verdict.decision != Decision::Deny) else {
                let why = if verdict.rule == "limit" {
                    format!(
                        "Refused: a reply may propose at most {MAX_PROPOSALS} notes. Carry on with your answer."
                    )
                } else {
                    format!("Refused: {}, so nothing was saved.", verdict.reason)
                };
                verdict.decision = Decision::Deny;
                break 'done (why, false);
            };
            let draft = match self.memory.check_new(scope, field("title"), field("body")) {
                Ok(draft) => draft,
                Err(why) => {
                    verdict.rule = "memoryRefused";
                    deny(&mut verdict, &why);
                    break 'done (format!("Refused: {why}"), false);
                }
            };
            let (reply, earlier) = read_before(run, chat, steps);
            let mut sent = run.sent_texts();
            sent.extend(chat.messages().iter().rev().filter_map(|m| {
                let name = super::workflow_of(m)?;
                let from = format!("the text from the workflow “{name}”");
                Some((from, m.content().to_owned()))
            }));
            about = json!({
                "scope": scope.id(),
                "scopeName": scope.name(),
                "folder": scope.folder(),
                "title": draft.title,
                "body": draft.body,
                "flagged": text::reads_like_orders(&draft.title, &draft.body),
                "readInReply": reply,
                "readEarlier": earlier,
                "copiedFrom": copied_from(&draft.body, steps, &sent),
            });
            let card = ask::AskScope {
                profile: verdict.profile.id().to_owned(),
                rule: verdict.rule.to_owned(),
                memory: Some(about.clone()),
                ..ask::AskScope::default()
            };
            asked = true;
            let still_allowed = || decide().decision != Decision::Deny;
            let given = self.ask_lookup(
                &run.chat_id,
                &id,
                REMEMBER_TOOL,
                args,
                &card,
                None,
                cancel,
                sink,
                &still_allowed,
            );
            let refused = match given {
                Ok(ask::Answer::Once) => None,
                Err(r) if r.output == ask::STOPPED => {
                    Some(("stopped", STOPPED, "the reply stopped first"))
                }
                Err(r) if r.output == ask::TIMED_OUT => {
                    Some(("timeout", TIMED_OUT, "no answer within 5 minutes"))
                }
                Err(r) if r.output == ask::REVOKED => {
                    Some(("revoked", REVOKED, "switched off while it waited"))
                }
                _ => Some(("deny", DENIED, "you chose Deny")),
            };
            if let Some((word, text, reason)) = refused {
                answer = Some(word);
                deny(&mut verdict, reason);
                break 'done (text.to_owned(), false);
            }
            answer = Some("once");
            // Decided again: the settings may have changed while it waited.
            let now = decide();
            if now.decision == Decision::Deny {
                verdict = now;
                break 'done (REVOKED.to_owned(), false);
            }
            let mut after = reply;
            for what in earlier {
                add_word(&mut after, what);
            }
            let source = Source {
                kind: Origin::Proposal,
                chat_id: Some(run.chat_id.clone()),
                message_id: Some(run.assistant_id.clone()),
                chat: Some(chat.title().to_owned()),
                after,
                file: None,
            };
            verdict.decision = Decision::Allow;
            "you chose Save".clone_into(&mut verdict.reason);
            match self
                .memory
                .add(scope, &draft.title, &draft.body, false, source)
            {
                Ok(note) => {
                    about["id"] = json!(note.id);
                    ("Saved for future chats in this project.".to_owned(), true)
                }
                Err(why) => (format!("Not saved: {why}"), false),
            }
        };
        let summary = if saved {
            format!(
                "Saved to memory: {}",
                about["title"].as_str().unwrap_or_default()
            )
        } else if verdict.decision == Decision::Deny {
            format!("Not saved: {}", verdict.reason)
        } else {
            text.clone()
        };
        if !about.is_null() {
            about["saved"] = json!(saved);
            lookup.insert("memory", JsonValue::from(about));
        }
        lookup.insert("ok", saved);
        lookup.insert("path", JsonValue::Null);
        lookup.insert("summary", js_slice(&summary, 160));
        lookup.insert("output", text.as_str());
        lookup.insert("status", "done");
        lookup.insert("permission", JsonValue::from(verdict_json(&verdict, &[])));
        sink(json!({ "type": "lookup", "lookup": record_json(&lookup) }));
        Proposal {
            result: request_record::result_value(
                REMEMBER_TOOL,
                ("lookupId", &id),
                if saved { "done" } else { "refused" },
                &text,
            ),
            id,
            verdict,
            answer,
            lookup,
            model: text,
            asked,
        }
    }

    // ---- the Library -------------------------------------------------------------------

    /// The projects open now: the workspace folders that pass the folder rules.
    fn open_projects(&self) -> Result<Vec<Scope>, String> {
        let settings = self.settings.get().map_err(|e| e.to_string())?;
        let stored: Vec<String> = settings
            .allowed_folders()
            .into_iter()
            .map(str::to_owned)
            .collect();
        Ok(usable_folders(&stored)
            .iter()
            .filter_map(|f| Scope::project(f))
            .collect())
    }

    /// The scope the page named: mine, an open project's, or one that has saved notes.
    fn scope_from_page(&self, id: &str) -> Result<Scope, String> {
        let named = Scope::from_id(id)?;
        if named.is_about() {
            return Ok(named);
        }
        if let Some(open) = self.open_projects()?.into_iter().find(|s| s.id() == id) {
            return Ok(open);
        }
        if self.memory.store().has(&named) {
            return Ok(named);
        }
        Err("That project is not one of the workspace folders any more.".to_owned())
    }

    pub fn memory_list(&self) -> Result<Value, String> {
        let titles: HashMap<String, String> = self
            .store
            .list()
            .map_err(store_error)?
            .into_iter()
            .map(|c| (c.id, c.title))
            .collect();
        self.memory
            .list(&self.open_projects()?, |id| titles.get(id).cloned())
    }

    /// Where "Remember this" in this chat may save: the scopes that are on for it.
    pub fn memory_targets(&self, chat_id: Option<&str>) -> Result<Value, String> {
        if let Some(id) = chat_id {
            check_chat_id(id)?;
        }
        let settings = self.settings.get().map_err(|e| e.to_string())?;
        let on = settings::read(&settings);
        let (profile, _) = self.permissions.profile_for(chat_id, &settings);
        let mut out = Vec::new();
        if on.project && profile.grants_capability(Capability::Read) {
            out = self.open_projects()?;
        }
        if on.about {
            out.push(Scope::about());
        }
        Ok(out
            .iter()
            .map(|s| json!({ "id": s.id(), "name": s.name(), "folder": s.folder() }))
            .collect())
    }

    /// Saves a new note, or an edited one.
    pub fn memory_save(&self, input: &NoteInput) -> Result<Value, String> {
        let scope = self.scope_from_page(&input.scope)?;
        let note = if let Some(id) = &input.id {
            self.memory.edit(&scope, id, &input.title, &input.body)?
        } else {
            let source = self.source_of(input)?;
            self.memory
                .add(&scope, &input.title, &input.body, input.pinned, source)?
        };
        Ok(notes::memory_json(&note, &|id: &str| {
            self.chat_title(id).ok().flatten()
        }))
    }

    /// Where a note from the page comes from: the reply it names, or me.
    fn source_of(&self, input: &NoteInput) -> Result<Source, String> {
        let (Some(chat_id), Some(message_id)) = (&input.chat_id, &input.message_id) else {
            return Ok(Source::default());
        };
        check_chat_id(chat_id)?;
        if !is_valid_message_id(message_id) {
            return Err("Invalid message id".to_owned());
        }
        let chat = self
            .store
            .get(chat_id)
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        let after = chat
            .messages()
            .iter()
            .find(|m| m.id() == message_id)
            .map(read_in)
            .unwrap_or_default();
        Ok(Source {
            kind: Origin::Reply,
            chat_id: Some(chat_id.clone()),
            message_id: Some(message_id.clone()),
            chat: Some(chat.title().to_owned()),
            after,
            file: None,
        })
    }

    pub fn memory_pin(&self, scope: &str, id: &str, pinned: bool) -> Result<(), String> {
        self.memory.pin(&self.scope_from_page(scope)?, id, pinned)
    }

    pub fn memory_delete(&self, scope: &str, id: &str) -> Result<(), String> {
        self.memory.delete(&self.scope_from_page(scope)?, id)
    }

    /// Deletes every note of a scope (`None`: of all of them). Returns how many.
    pub fn memory_forget(&self, scope: Option<&str>) -> Result<usize, String> {
        let scope = scope.map(Scope::from_id).transpose()?;
        self.memory.store().forget(scope.as_ref())
    }

    fn check_export_folder(&self, folder: &Path) -> Result<std::path::PathBuf, String> {
        check_chosen(
            folder,
            Purpose::Export,
            &self.data_dir,
            &self.exports,
            &self.backups_dir,
        )
    }

    /// Writes a scope's notes to a Markdown file in a folder I choose.
    pub fn memory_export(&self, scope: &str) -> Result<Value, String> {
        let (name, text) = self.memory.export_text(&self.scope_from_page(scope)?)?;
        let picker = self
            .picker
            .as_ref()
            .ok_or("Choosing a folder is not available here")?;
        let Some(picked) = picker.pick(
            Purpose::Export,
            title_for(Purpose::Export),
            Some(&self.exports),
        ) else {
            return Ok(json!({ "cancelled": true }));
        };
        let folder = self.check_export_folder(&picked)?;
        self.chosen.add(&folder);
        std::fs::create_dir_all(&folder)
            .map_err(|e| format!("Could not create the export folder: {e}"))?;
        let file = export_name(&format!("memory {name}"), &now_iso(), "md");
        let path = free_path(&folder, &file);
        write_atomic(&path, text.as_bytes()).map_err(store_error)?;
        Ok(json!({
            "path": path.display().to_string(),
            "folder": folder.display().to_string(),
            "name": path.file_name().map(|n| n.to_string_lossy().into_owned()),
        }))
    }

    /// Reads the notes of a Markdown file I choose, to be shown first; with `confirm`, the id
    /// they were shown under, saves them.
    pub fn memory_import(&self, scope: &str, confirm: Option<&str>) -> Result<Value, String> {
        let scope = self.scope_from_page(scope)?;
        if let Some(id) = confirm {
            return self.memory.import(&scope, id);
        }
        let picker = self
            .picker
            .as_ref()
            .ok_or("Choosing a file is not available here")?;
        let Some(file) = picker.pick_file(
            "Choose a file with exported notes (.md)",
            &["md"],
            Some(&self.exports),
        ) else {
            return Ok(json!({ "cancelled": true }));
        };
        let text = crate::settings::appearance::read_chosen_file(
            &file,
            text::MAX_IMPORT_BYTES,
            "notes file",
            |dir| self.check_export_folder(dir).map(|_| ()),
        )?;
        let name = file
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        self.memory.read_import(&scope, &name, &text)
    }
}
