//! What the Library, a reply and the message box ask of memory.

use super::select::{self, Candidate};
use super::settings::MemorySettings;
use super::store::{Listed, Memory, MemoryStore, Origin, Scope, Shelf, Source, Use};
use super::text::{self, Draft};
use crate::chat::context::defaults_on;
use crate::chat::service::js_len;
use crate::knowledge::index::Embedding;
use crate::knowledge::search::{QUERY_TIMEOUT, Room, is_small_talk, search_text};
use crate::retrieval::{
    EMBEDDING_CPU_KEY, cosine, document_input, embedding_setting, hash, query_input,
};
use observatory_chats::{Settings, new_chat_id, now_iso};
use observatory_ollama::{CancelToken, OllamaClient};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub const REMOTE: &str = "Memory was not used: this model runs on another computer, and saved notes are never sent to another computer.";
const NO_ROOM: &str = "The chat fills the model’s memory, so there was no room for saved notes.";
const NOTHING_SAVED: &str = "No notes are saved for this chat yet.";
const NOTHING_FOUND: &str = "No saved note matched this message.";
/// With less room than this (in characters) nothing is sent.
const LEAST_ROOM: usize = 60;
/// Notes embedded in one request, and how long a reply waits for all of them.
const BATCH: usize = 32;
const EMBED_ALL: Duration = Duration::from_secs(20);
/// Vectors kept in memory; more than this starts afresh.
const VECTORS_KEPT: usize = 4_000;

/// The notes of a file that were shown and are not saved yet.
struct Waiting {
    id: String,
    scope: Scope,
    file: String,
    notes: Vec<Draft>,
}

pub struct MemoryService {
    store: MemoryStore,
    /// The loopback client. Nothing here talks to another computer.
    client: OllamaClient,
    /// By the embedding model's identity and the text's hash.
    vectors: Mutex<HashMap<String, Vec<f32>>>,
    /// The last import that was shown.
    waiting: Mutex<Option<Waiting>>,
}

/// What one message gets.
pub struct Retrieved {
    /// The user-role message to send, when any note was chosen.
    pub message: Option<String>,
    /// The request record's `memory`.
    pub record: Value,
}

/// Which scopes a reply uses: the project's folders come from the caller, which knows the
/// chat's profile.
pub fn scopes(settings: &MemorySettings, folders: &[String]) -> Vec<Scope> {
    let mut out: Vec<Scope> = Vec::new();
    if settings.project {
        for scope in folders.iter().filter_map(|f| Scope::project(f)) {
            if !out.contains(&scope) {
                out.push(scope);
            }
        }
    }
    if settings.about {
        out.push(Scope::about());
    }
    out
}

/// The record of a reply that used no notes and why. `quiet`: nothing to say under the reply.
pub fn unused(note: &str, quiet: bool) -> Value {
    json!({ "scopes": [], "memories": [], "note": note, "quiet": quiet })
}

impl MemoryService {
    pub fn new(dir: PathBuf, client: OllamaClient) -> Self {
        Self {
            store: MemoryStore::new(dir),
            client,
            vectors: Mutex::default(),
            waiting: Mutex::default(),
        }
    }

    pub fn store(&self) -> &MemoryStore {
        &self.store
    }

    // ---- the page ----------------------------------------------------------------------

    /// Every scope with its notes. `title` gives a chat's title now (`None`: it is gone).
    pub fn list(
        &self,
        current: &[Scope],
        title: impl Fn(&str) -> Option<String>,
    ) -> Result<Value, String> {
        let Listed { shelves, damaged } = self.store.list()?;
        let mut scopes: Vec<Value> = shelves
            .iter()
            .map(|shelf| match shelf {
                Shelf::Good(scope, book) => {
                    let mut v = scope_json(scope, "ok", current);
                    v["memories"] = book
                        .memories
                        .iter()
                        .map(|m| memory_json(m, &title))
                        .collect();
                    v
                }
                Shelf::Newer(scope) => {
                    let mut v = scope_json(scope, "newer", current);
                    v["reason"] = json!(
                        "Saved by a newer version of Observatory. Update the app to use these notes."
                    );
                    v
                }
                Shelf::Unread(scope, why) => {
                    let mut v = scope_json(scope, "unread", current);
                    v["reason"] = json!(why);
                    v
                }
            })
            .collect();
        // Mine and the open projects are offered before anything is saved in them.
        let mut missing: Vec<&Scope> = Vec::new();
        let about = Scope::about();
        for scope in std::iter::once(&about).chain(current) {
            let known = scopes.iter().any(|s| s["id"] == scope.id());
            if !known && !missing.contains(&scope) {
                missing.push(scope);
            }
        }
        scopes.extend(missing.into_iter().map(|s| scope_json(s, "ok", current)));
        scopes.sort_by_key(|s| {
            (
                s["id"] != "about",
                s["current"] != true,
                s["name"].as_str().unwrap_or_default().to_lowercase(),
            )
        });
        Ok(json!({
            "scopes": scopes,
            "damaged": damaged,
            "maxNotes": super::store::MAX_NOTES,
            "maxTitle": text::MAX_TITLE,
            "maxBody": text::MAX_BODY,
        }))
    }

    /// Checks and saves a new note.
    pub fn add(
        &self,
        scope: &Scope,
        title: &str,
        body: &str,
        pinned: bool,
        source: Source,
    ) -> Result<Memory, String> {
        let draft = text::check(title, body)?;
        self.store
            .change(scope, |book| book.add(draft, pinned, source).cloned())
    }

    /// Checks a proposed note before it is shown: its text, and that it is new.
    pub fn check_new(&self, scope: &Scope, title: &str, body: &str) -> Result<Draft, String> {
        let draft = text::check(title, body)?;
        let same = |m: &Memory| m.title == draft.title && m.body == draft.body;
        if self.store.read(scope)?.iter().any(same) {
            return Err("This exact note is already saved here.".to_owned());
        }
        Ok(draft)
    }

    pub fn edit(&self, scope: &Scope, id: &str, title: &str, body: &str) -> Result<Memory, String> {
        let draft = text::check(title, body)?;
        self.store.change(scope, |book| {
            book.refuse_double(&draft, Some(id))?;
            let note = book.find(id)?;
            note.title = draft.title;
            note.body = draft.body;
            note.updated_at = now_iso();
            Ok(note.clone())
        })
    }

    pub fn pin(&self, scope: &Scope, id: &str, pinned: bool) -> Result<(), String> {
        self.store.change(scope, |book| {
            let note = book.find(id)?;
            if pinned != note.pinned_at.is_some() {
                note.pinned_at = pinned.then(now_iso);
            }
            Ok(())
        })
    }

    pub fn delete(&self, scope: &Scope, id: &str) -> Result<(), String> {
        self.store.change(scope, |book| {
            book.find(id)?;
            book.memories.retain(|m| m.id != id);
            Ok(())
        })
    }

    /// The notes of a scope as the text of a Markdown file, with the scope's name.
    pub fn export_text(&self, scope: &Scope) -> Result<(String, String), String> {
        let name = self
            .store
            .list()?
            .shelves
            .iter()
            .find_map(|s| match s {
                Shelf::Good(found, _) if found.id() == scope.id() => Some(found.name()),
                _ => None,
            })
            .unwrap_or_else(|| scope.name());
        let notes = self.store.read(scope)?;
        if notes.is_empty() {
            return Err("There are no notes here to export.".to_owned());
        }
        let text = text::to_markdown(&name, &notes);
        Ok((name, text))
    }

    /// Reads an exported file for the page to show. Nothing is saved: the notes that can be are
    /// kept here until [`Self::import`] is told to save exactly them.
    pub fn read_import(&self, scope: &Scope, file: &str, text: &str) -> Result<Value, String> {
        let parsed = text::from_markdown(text)?;
        let here = self.store.read(scope)?;
        let mut notes: Vec<Draft> = Vec::new();
        let mut shown: Vec<Value> = Vec::new();
        for note in parsed {
            shown.push(match text::check(&note.title, &note.body) {
                Err(reason) => json!({
                    "title": note.title.chars().take(text::MAX_TITLE).collect::<String>(),
                    "reason": reason,
                }),
                Ok(draft) => {
                    let double = notes.contains(&draft)
                        || here
                            .iter()
                            .any(|m| m.title == draft.title && m.body == draft.body);
                    let shown = json!({
                        "title": draft.title, "body": draft.body, "double": double,
                        "flagged": text::reads_like_orders(&draft.title, &draft.body),
                    });
                    if !double {
                        notes.push(draft);
                    }
                    shown
                }
            });
        }
        let id = new_chat_id();
        *self.waiting() = Some(Waiting {
            id: id.clone(),
            scope: scope.clone(),
            file: file.to_owned(),
            notes,
        });
        Ok(json!({ "id": id, "file": file, "notes": shown }))
    }

    fn waiting(&self) -> MutexGuard<'_, Option<Waiting>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Saves the notes that [`Self::read_import`] showed under `id`, never pinned. One that
    /// can't be saved any more is named with the reason; one that is there by now is no error.
    pub fn import(&self, scope: &Scope, id: &str) -> Result<Value, String> {
        let found = self
            .waiting()
            .take_if(|w| w.id == id && w.scope.id() == scope.id());
        let Some(Waiting { file, notes, .. }) = found else {
            return Err("That import is no longer waiting. Choose the file again.".to_owned());
        };
        self.store.change(scope, |book| {
            let mut added = 0;
            let mut double = 0;
            let mut refused: Vec<Value> = Vec::new();
            for draft in notes {
                if book.refuse_double(&draft, None).is_err() {
                    double += 1;
                    continue;
                }
                let title = draft.title.clone();
                let source = Source {
                    kind: Origin::Import,
                    file: Some(file.clone()),
                    ..Source::default()
                };
                match book.add(draft, false, source) {
                    Ok(_) => added += 1,
                    Err(reason) => refused.push(json!({ "title": title, "reason": reason })),
                }
            }
            Ok(json!({ "added": added, "double": double, "refused": refused }))
        })
    }

    // ---- a reply -----------------------------------------------------------------------

    /// The most characters the notes of `scopes` could take, for the meter.
    pub fn size(&self, scopes: &[Scope], per_token: f64) -> usize {
        scopes
            .iter()
            .flat_map(|scope| {
                let notes = self.store.read(scope).unwrap_or_default();
                notes
                    .iter()
                    .map(|note| Candidate { scope, note }.size(per_token))
                    .collect::<Vec<_>>()
            })
            .sum()
    }

    /// Chooses the notes for a message and writes the message that carries them. `room` is the
    /// most of them the request has space for.
    pub fn retrieve(
        &self,
        scopes: &[Scope],
        question: &str,
        previous: Option<&str>,
        room: Room,
        settings: &Settings,
        cancel: &CancelToken,
    ) -> Retrieved {
        // What went wrong is said under the reply; what is only good to know is not.
        let mut problems: Vec<String> = Vec::new();
        let mut hints: Vec<String> = Vec::new();
        let books: Vec<(&Scope, Vec<Memory>)> = scopes
            .iter()
            .filter_map(|scope| match self.store.read(scope) {
                Ok(notes) => Some((scope, notes)),
                Err(e) => {
                    problems.push(format!("{}: {e}", scope.name()));
                    None
                }
            })
            .collect();
        let notes: Vec<Candidate<'_>> = books
            .iter()
            .flat_map(|(scope, notes)| notes.iter().map(move |note| Candidate { scope, note }))
            .collect();
        let mut record = json!({
            "scopes": scopes.iter().map(|s| json!({"id": s.id(), "name": s.name()})).collect::<Vec<_>>(),
            "budget": room.chars,
            "memories": [],
        });
        let mut message = None;
        if notes.is_empty() {
            hints.push(NOTHING_SAVED.to_owned());
        } else if room.chars < select::frame_size() + LEAST_ROOM {
            problems.push(NO_ROOM.to_owned());
        } else {
            let query = (!question.trim().is_empty() && !is_small_talk(question))
                .then(|| search_text(question, previous));
            let mut similar = Vec::new();
            if let Some(query) = &query
                && notes.iter().any(|c| c.note.pinned_at.is_none())
            {
                match self.similarities(&notes, query, settings, cancel) {
                    Ok(found) => similar = found,
                    Err(why) => hints.push(why),
                }
            }
            let chosen = select::choose(&notes, query.as_deref(), &similar, room);
            if chosen.pinned_left_out > 0 {
                problems.push(format!(
                    "{} pinned {} did not fit in the memory limit. Raise the limit in Library › Memory, or unpin or shorten some.",
                    chosen.pinned_left_out,
                    if chosen.pinned_left_out == 1 { "note" } else { "notes" }
                ));
            }
            if chosen.notes.is_empty() {
                hints.push(NOTHING_FOUND.to_owned());
            } else {
                let text = select::message(&chosen.notes);
                record["sentChars"] = json!(js_len(&text));
                record["message"] = json!(text);
                message = Some(text);
            }
            record["memories"] = Value::Array(chosen.notes);
        }
        record["quiet"] = json!(problems.is_empty() && message.is_none());
        problems.extend(hints);
        if !problems.is_empty() {
            record["note"] = json!(problems.join(" "));
        }
        Retrieved { message, record }
    }

    /// Each note's similarity to the question. Err: why only keywords were used.
    fn similarities(
        &self,
        notes: &[Candidate<'_>],
        query: &str,
        settings: &Settings,
        cancel: &CancelToken,
    ) -> Result<Vec<Option<f32>>, String> {
        let found = Embedding::find(&self.client, embedding_setting(settings));
        let Embedding::Ready { name, identity } = &found else {
            return Err(
                "Notes were matched by keywords only: no embedding model is ready.".to_owned(),
            );
        };
        const FAILED: &str =
            "The embedding model did not answer, so notes were matched by keywords only.";
        let cpu_only = defaults_on(settings, EMBEDDING_CPU_KEY);
        let started = Instant::now();
        let embed = |inputs: &[String]| {
            let left = EMBED_ALL.saturating_sub(started.elapsed());
            if left.is_zero() {
                return None;
            }
            self.client
                .clone()
                .with_timeout(QUERY_TIMEOUT.min(left))
                .embed(name, inputs, cpu_only, cancel)
                .ok()
                .filter(|v| v.len() == inputs.len())
        };
        let query: String = crate::dev::tools::js_slice(query, 2000);
        let question = embed(&[query_input(name, &query)])
            .and_then(|v| v.into_iter().next())
            .ok_or(FAILED)?;
        let texts: Vec<String> = notes
            .iter()
            .map(|c| document_input(name, &c.note.title, &c.note.body))
            .collect();
        let keys: Vec<String> = texts
            .iter()
            .map(|t| format!("{identity}\n{}", hash(t.as_bytes())))
            .collect();
        let vectors = || self.vectors.lock().unwrap_or_else(PoisonError::into_inner);
        let missing: Vec<usize> = {
            let mut kept = vectors();
            if kept.len() > VECTORS_KEPT {
                kept.clear();
            }
            (0..texts.len())
                .filter(|&i| !kept.contains_key(&keys[i]))
                .collect()
        };
        for batch in missing.chunks(BATCH) {
            let inputs: Vec<String> = batch.iter().map(|&i| texts[i].clone()).collect();
            // The rest is found by keywords this time, and tried again with the next message.
            let Some(made) = embed(&inputs) else { break };
            let mut kept = vectors();
            for (&i, vector) in batch.iter().zip(made) {
                kept.insert(keys[i].clone(), vector);
            }
        }
        let kept = vectors();
        Ok(keys
            .iter()
            .map(|key| kept.get(key).and_then(|v| cosine(&question, v)))
            .collect())
    }

    /// Writes down that a reply was sent these notes (the record's `memories`). A note that
    /// is gone by now, or a file that can't be written, changes nothing about the reply.
    pub fn note_use(&self, used: &[Value], chat_id: &str, message_id: &str) {
        let mut by_scope: HashMap<&str, Vec<&str>> = HashMap::new();
        for note in used {
            if let (Some(scope), Some(id)) = (note["scope"].as_str(), note["id"].as_str()) {
                by_scope.entry(scope).or_default().push(id);
            }
        }
        let at = now_iso();
        for (scope, ids) in by_scope {
            let Ok(scope) = Scope::from_id(scope) else {
                continue;
            };
            let _ = self.store.change(&scope, |book| {
                let mut any = false;
                for note in &mut book.memories {
                    if ids.contains(&note.id.as_str()) {
                        any = true;
                        note.note_use(Use {
                            chat_id: chat_id.to_owned(),
                            message_id: message_id.to_owned(),
                            at: at.clone(),
                        });
                    }
                }
                if any { Ok(()) } else { Err(String::new()) }
            });
        }
    }
}

fn scope_json(scope: &Scope, state: &str, current: &[Scope]) -> Value {
    json!({
        "id": scope.id(),
        "kind": if scope.is_about() { "about" } else { "project" },
        "name": scope.name(),
        "folder": scope.folder(),
        "state": state,
        // One of the workspace folders now.
        "current": current.iter().any(|c| c.id() == scope.id()),
        "memories": [],
    })
}

pub fn memory_json(note: &Memory, title: &impl Fn(&str) -> Option<String>) -> Value {
    let mut v = serde_json::to_value(note).unwrap_or(Value::Null);
    v["pinned"] = json!(note.pinned_at.is_some());
    v["flagged"] = json!(text::reads_like_orders(&note.title, &note.body));
    // The chats that used it, each once, newest first.
    let mut chats: Vec<Value> = Vec::new();
    for used in &note.used_in {
        if !chats.iter().any(|c| c["id"] == used.chat_id.as_str()) {
            chats.push(json!({ "id": used.chat_id, "title": title(&used.chat_id), "at": used.at }));
        }
    }
    v["usedIn"] = json!(chats);
    if let Some(id) = &note.source.chat_id {
        // Whether the chat it came from can still be opened.
        v["source"]["open"] = json!(title(id).is_some());
    }
    v
}
