//! S16: a chat that may search knowledge collections. The choice is the chat's own (additive
//! `knowledge` key, a list of collection ids, absent when off). Passages for the newest question
//! are found once, before the first request, and go in their own user-role message right after
//! it, so the system message and the earlier conversation stay the same from turn to turn. See
//! `docs/architecture/2026-12-24-knowledge-collections.md`.

use super::checks::{check_chat_id, store_error};
use super::turn::TurnRun;
use super::{ChatService, NOT_FOUND, js_len};
use crate::chat::context::{self, ContextPolicy};
use crate::knowledge::search::{LEAST_ROOM, Room};
use crate::knowledge::{KnowledgeService, limits, service as collections};
use crate::retrieval::cost;
use crate::settings::service::Setup;
use observatory_chats::{Chat, JsonValue, is_valid_message_id};
use observatory_ollama::{CancelToken, ContextLimits, Delivery};
use serde_json::{Value, json};
use std::sync::Arc;

/// The chat key that holds the chosen collections.
pub(super) const KEY: &str = "knowledge";
/// The context assumed when nothing says how big it is, and characters per token when a
/// budget must not be too big (as the workspace budget has it).
const DEFAULT_CONTEXT: u64 = 8192;
const SAFE_CHARS_PER_TOKEN: f64 = 3.0;

/// The collections a chat may search (empty: knowledge is off).
pub(super) fn chosen(chat: &Chat) -> Vec<String> {
    let ids: Vec<String> = chat
        .get(KEY)
        .and_then(JsonValue::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    collections::check_ids(&ids).unwrap_or_default()
}

/// Saves the choice in the chat; off removes the key, so such a chat's file is as it always was.
pub(super) fn choose(chat: &mut Chat, ids: &[String]) {
    if ids.is_empty() {
        chat.remove(KEY);
    } else {
        chat.set(
            KEY,
            ids.iter()
                .map(|id| JsonValue::from(id.as_str()))
                .collect::<Vec<_>>(),
        );
    }
}

/// Passages never go to another computer: refused before anything is read, saved or sent.
pub(super) fn check_local(setup: &Setup, ids: &[String]) -> Result<(), String> {
    if ids.is_empty() || !setup.destination().remote {
        Ok(())
    } else {
        Err(collections::REMOTE.to_owned())
    }
}

/// The most characters of passages one question may carry: the setting, and never more than
/// half of what the context has left after the prompt so far and a third for the reply. A chat
/// in a script with about a token for each character measures few characters per token, so its
/// context holds as few.
fn room(setup: &Setup, prompt_chars: usize, chars_per_token: f64) -> usize {
    let wanted = limits::read(&setup.settings).answer_tokens as f64 * chars_per_token;
    let context = setup.context_limit.unwrap_or(DEFAULT_CONTEXT) as f64
        * chars_per_token.min(SAFE_CHARS_PER_TOKEN);
    let left = (context * 2.0 / 3.0 - prompt_chars as f64).max(0.0) / 2.0;
    wanted.min(left) as usize
}

/// [`room`] for a reply's first request. The newest question may be in a script that takes more
/// tokens than its length says, and nothing has measured it yet.
fn room_now(run: &TurnRun, question: &str, per_token: f64) -> Room {
    let extra = cost(question, per_token).saturating_sub(js_len(question));
    Room {
        chars: room(&run.setup, run.base_chars + extra, per_token),
        per_token,
    }
}

/// Adds the most the passages may cost to the meter's estimate.
pub(super) fn add_to_estimate(
    estimate: &mut Value,
    setup: &Setup,
    limits: ContextLimits,
    policy: ContextPolicy,
) {
    let per = estimate["charsPerToken"]
        .as_f64()
        .filter(|n| *n > 0.0)
        .unwrap_or(context::DEFAULT_CHARS_PER_TOKEN);
    let before = estimate["tokens"].as_u64().unwrap_or(0);
    let chars = room(setup, (before as f64 * per) as usize, per);
    if chars < LEAST_ROOM {
        return;
    }
    let tokens = before + (chars as f64 / per).ceil() as u64 + context::MESSAGE_OVERHEAD_TOKENS;
    let reserve = context::reserve_tokens(&setup.options, limits.effective, policy);
    estimate["tokens"] = json!(tokens);
    estimate["level"] = json!(context::level(tokens, reserve, limits.effective, policy));
    estimate["parts"]["knowledge"] = json!(chars);
}

impl ChatService {
    /// The collections, for the Knowledge page and the backup (one store, one lock).
    pub fn knowledge(&self) -> Arc<KnowledgeService> {
        Arc::clone(&self.knowledge)
    }

    /// Finds the passages for the newest question, on the reply's own thread. Nothing happens
    /// when the chat has no collections, or for a model on another computer (refused earlier;
    /// checked again here so passages can never follow a change of connection).
    pub(super) fn add_knowledge(&self, run: &mut TurnRun, chat: &Chat, cancel: &CancelToken) {
        // S18a: a quick ask never searches, even in a chat that has collections.
        if run.setup.chat_only {
            return;
        }
        let ids = chosen(chat);
        if ids.is_empty() || run.setup.destination().remote {
            return;
        }
        let mut questions = chat.messages().iter().rev().filter(|m| m.role() == "user");
        let question = questions.next().map_or("", |m| m.content());
        let previous = questions.next().map(|m| m.content());
        let per_token = context::calibration(chat).chars_per_token;
        let found = self.knowledge.retrieve(
            &ids,
            question,
            previous,
            room_now(run, question, per_token),
            &run.setup.settings,
            cancel,
        );
        run.knowledge_message = found.message;
        run.record.knowledge = Some(found.record);
    }

    /// After older messages were summarised (or the context changed): looks again when there
    /// is now at least twice the room there was.
    pub(super) fn refresh_knowledge(&self, run: &mut TurnRun, chat: &Chat, cancel: &CancelToken) {
        let Some(had) = run
            .record
            .knowledge
            .as_ref()
            .and_then(|k| k["budget"].as_u64())
        else {
            return;
        };
        let per_token = context::calibration(chat).chars_per_token;
        let question = chat.messages().iter().rfind(|m| m.role() == "user");
        let now = room_now(run, question.map_or("", |m| m.content()), per_token).chars;
        if now >= LEAST_ROOM && now as u64 >= had.saturating_mul(2) {
            self.add_knowledge(run, chat, cancel);
        }
    }

    /// The record says what was sent, so passages that never left are not listed as used.
    pub(super) fn settle_knowledge(run: &mut TurnRun) {
        if run.record.delivery == Delivery::NotSent
            && let Some(record) = &mut run.record.knowledge
        {
            *record = json!({
                "collections": record["collections"], "budget": record["budget"],
                "passages": [], "note": "The request was not sent, so no passages were used.",
            });
        }
    }

    /// Chooses which collections a chat may search; an empty list turns knowledge off. Returns
    /// the saved list. The chat keeps its place in the list.
    pub fn knowledge_set(&self, chat_id: &str, ids: &[String]) -> Result<Vec<String>, String> {
        check_chat_id(chat_id)?;
        let ids = collections::check_ids(ids)?;
        self.store
            .update_keep_time(chat_id, |c| {
                let changed = chosen(c) != ids;
                if changed {
                    choose(c, &ids);
                }
                changed
            })
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        Ok(ids)
    }

    /// How each passage an answer used compares with its file and collection now, in the
    /// answer's order (see [`KnowledgeService::compare`]).
    pub fn knowledge_used(
        &self,
        chat_id: &str,
        message_id: &str,
    ) -> Result<Vec<&'static str>, String> {
        check_chat_id(chat_id)?;
        if !is_valid_message_id(message_id) {
            return Err("Invalid message id".to_owned());
        }
        let chat = self
            .store
            .get(chat_id)
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        let record = chat
            .messages()
            .iter()
            .find(|m| m.id() == message_id)
            .and_then(|m| m.get("request"))
            .map(JsonValue::to_serde_json)
            .ok_or("That reply has no record of what was sent.")?;
        let passages = record
            .pointer("/knowledge/passages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(self.knowledge.compare(&passages))
    }
}
