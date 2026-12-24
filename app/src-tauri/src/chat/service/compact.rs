//! S5 (D15): the pre-send estimate for the context meter, and manual compaction ("Summarise
//! older messages…"): write a summary of a range of whole turns with the same provider, show
//! it for review, save it as derived context, or remove it again. Original messages are never
//! changed or deleted (see `crate::chat::context`).

use super::checks::{check_chat_id, store_error};
use super::request::{Prepared, build_request};
use super::{ChatService, NOT_FOUND, js_len};
use crate::chat::context::{self, Active, MAX_SUMMARY_CHARS, SUMMARIES};
use crate::events::EventKind;
use crate::settings::service::Setup;
use crate::skills::session::{SkillSession, Where, prepare_skills};
use crate::uploads::service as upload_service;
use observatory_chats::{Chat, Message, is_valid_message_id, new_message_id, now_iso};
use observatory_ollama::{
    CancelToken, ChatEvent, ChatRequestInput, ContextLimits, ContextSource, FinishReason,
    HistoryMessage,
};
use serde_json::{Value, json};

/// The longest draft the estimate measures (the message limit).
const MAX_DRAFT_CHARS: usize = super::MAX_MESSAGE_CHARS;

pub(super) fn compact_range(
    chat: &Chat,
    history: &[HistoryMessage],
    active: &[Active],
    limits: ContextLimits,
    automatic: bool,
) -> Option<(usize, usize)> {
    let per_token = context::calibration(chat)
        .chars_per_token
        .min(context::DEFAULT_CHARS_PER_TOKEN);
    let input_chars = (limits
        .effective
        .saturating_sub(summary_reserve(limits.effective) + 16) as f64
        * per_token) as usize;
    context::compact_range(
        chat,
        history,
        active,
        input_chars.saturating_sub(js_len(context::COMPACT_INSTRUCTIONS)),
        automatic,
    )
}

fn summary_reserve(effective: u64) -> u64 {
    (effective / 8).clamp(16, 384)
}

pub(super) fn should_compact(setup: &Setup, limits: ContextLimits, needed: u64) -> bool {
    let threshold = if limits.source == ContextSource::Default {
        100
    } else {
        context::AUTO_COMPACT_PCT
    };
    !setup.destination().remote
        && context::defaults_on(&setup.settings, context::AUTO_COMPACT_KEY)
        && u128::from(needed) * 100 > u128::from(limits.effective) * u128::from(threshold)
}

impl ChatService {
    /// [`Self::estimate_for`] a chat's own saved knowledge choice.
    #[cfg(test)]
    pub fn estimate(
        &self,
        chat_id: Option<&str>,
        model: &str,
        draft: &str,
        attachments: &[String],
    ) -> Result<Value, String> {
        self.estimate_for(chat_id, model, draft, attachments, &[])
    }

    /// The context meter's numbers before sending (`chat_estimate`): the full next request
    /// (system prompt, skills, tool definitions, the chat with its summaries applied, attached
    /// files, and the draft with the files waiting to be sent) as a token estimate, the reply
    /// allowance, the effective context and where it came from, the active summaries and the
    /// messages they exclude. Never sends anything to the model (it reads `/api/show` and, when
    /// nothing else sets the context, `/api/ps`).
    /// `knowledge` is a new chat's choice of collections; an existing chat has its own.
    pub fn estimate_for(
        &self,
        chat_id: Option<&str>,
        model: &str,
        draft: &str,
        attachments: &[String],
        knowledge: &[String],
    ) -> Result<Value, String> {
        if js_len(draft) > MAX_DRAFT_CHARS {
            return Err(format!(
                "Message is too long (max {MAX_DRAFT_CHARS} characters)"
            ));
        }
        let (setup, limits) = self.resolve_model(model)?;
        // S2b: the chat's profile decides whether file tools would be offered (and counted).
        let setup = self.with_profile(setup, chat_id);
        let mut chat = match chat_id {
            Some(id) => {
                check_chat_id(id)?;
                self.store
                    .get(id)
                    .map_err(store_error)?
                    .ok_or_else(|| NOT_FOUND.to_owned())?
            }
            None => Chat::parse(r#"{"id":"","title":"","messages":[]}"#)?,
        };
        // The draft and its files, as they would be sent next (files not yet sent only).
        let files = upload_service::resolve_new(&self.uploads, attachments).unwrap_or_default();
        let images = files.iter().filter(|f| f.kind() == "image").count();
        let draft_file_chars: usize = files
            .iter()
            .filter(|f| f.kind() != "image")
            .map(|f| js_len(f.text()))
            .sum();
        if !draft.is_empty() || !files.is_empty() {
            chat.messages_mut().push(Message::user(draft, Vec::new()));
        }
        // A `/name` the skills list does not know is refused only when sending. The estimate
        // never writes to the skills audit log.
        let mut skills = self
            .estimate_skills(&setup, draft)
            .or_else(|_| self.estimate_skills(&setup, ""))?;
        // Images are counted, not read: the estimate never loads picture bytes.
        let Prepared {
            history,
            system_prompt,
            active,
            spans,
            ..
        } = self.prepare(&chat, &setup, &mut skills, false);
        let compactable = !setup.destination().remote
            && compact_range(&chat, &history, &active, limits, false).is_some();
        let request = build_request(
            self.provider.as_ref(),
            &setup,
            &history,
            &system_prompt,
            &skills,
            &spans,
            &[],
            setup.developer,
            true,
            true,
            skills.can_offer_tool(),
            0,
        )?;
        let mut estimate = self.estimate_of(&chat, &history, &request, &active, &setup, limits);
        // The draft's own part, and its files and images, on top of what the body measured.
        let vision_images = if setup.details.vision {
            images + stored_images(&chat, &spans, &self.uploads)
        } else {
            0
        };
        add_draft(
            &mut estimate,
            js_len(draft),
            draft_file_chars,
            vision_images,
            &setup,
            limits,
            self.policy,
        );
        self.add_memory_to_estimate(&mut estimate, &setup, limits);
        let searches = if chat_id.is_some() {
            !super::knowledge::chosen(&chat).is_empty()
        } else {
            !knowledge.is_empty()
        };
        if searches && !setup.destination().remote {
            super::knowledge::add_to_estimate(&mut estimate, &setup, limits, self.policy);
        }
        let needed =
            estimate["tokens"].as_u64().unwrap_or(0) + estimate["reserve"].as_u64().unwrap_or(0);
        let auto_compact = should_compact(&setup, limits, needed)
            && compact_range(&chat, &history, &active, limits, true).is_some();
        let excluded: usize = active.iter().map(|a| a.last - a.first + 1).sum();
        let last_reply = chat
            .messages()
            .iter()
            .rev()
            .find(|m| m.role() == "assistant" && m.stats().is_some())
            .and_then(Message::stats)
            .map(|s| {
                json!({
                    "promptTokens": s.get("promptTokens").map(|v| v.to_serde_json()),
                    "outputTokens": s.get("outputTokens").map(|v| v.to_serde_json()),
                })
            });
        Ok(json!({
            "model": setup.details.name,
            "estimate": estimate,
            "summaries": active.iter().map(Active::to_json).collect::<Vec<_>>(),
            "excluded": excluded,
            "messages": chat.messages().len(),
            "lastReply": last_reply,
            "warnPct": self.policy.warn_pct,
            "canCompact": compactable,
            "canAutoCompact": auto_compact,
        }))
    }

    /// The reply's skills as `skills_for` sets them up, without an audit trail (an estimate
    /// loads nothing for real).
    fn estimate_skills(
        &self,
        setup: &crate::settings::service::Setup,
        slash_text: &str,
    ) -> Result<SkillSession, String> {
        prepare_skills(
            &self.skills,
            None,
            &setup.settings,
            setup.details.tools,
            setup.context_limit,
            Some(slash_text),
            Where {
                place: "chat".to_owned(),
                chat_id: None,
                model: setup.details.name.clone(),
                mode: if setup.developer { "developer" } else { "chat" }.to_owned(),
            },
        )
    }

    /// Writes a summary of messages `first_id..=last_id` (whole turns) with `model`, through
    /// the same provider, and returns it for review. Nothing is saved. The chat counts as busy
    /// while it runs, so `stop` cancels it.
    #[cfg(test)]
    pub fn summarise(
        &self,
        chat_id: &str,
        first_id: &str,
        last_id: &str,
        model: &str,
    ) -> Result<Value, String> {
        let shown = remote_ollama_shown(self, model);
        self.summarise_to(chat_id, first_id, last_id, model, &shown)
    }

    /// [`Self::summarise`] bound to the computer the dialog named (H8): `shown` is
    /// `"local"` for this PC or the other computer's address. If the model now resolves
    /// anywhere else, nothing is sent.
    pub fn summarise_to(
        &self,
        chat_id: &str,
        first_id: &str,
        last_id: &str,
        model: &str,
        shown: &str,
    ) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        let guard = self.claim(chat_id)?;
        let (setup, limits) = self.resolve_model_cancellable(model, &guard.cancel)?;
        let resolved = if setup.destination().remote {
            setup.destination().origin.as_str()
        } else {
            "local"
        };
        if resolved != shown {
            return Err(
                "The computer for this model changed, so nothing was sent. Close this, check the model, and try again."
                    .to_owned(),
            );
        }
        let chat = self
            .store
            .get(chat_id)
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        let (first, last) = context::covered_range(&chat, first_id, last_id)?;
        // Review step 1: the transcript obeys the chat's history choice for this computer.
        let (left_out, ask) = super::switch::left_out(&chat, chat.messages(), setup.destination());
        if first < left_out {
            return Err(match ask {
                Some(through) => super::switch::ask(&chat, setup.destination(), &through),
                None => format!(
                    "You chose to start fresh on {}, so messages from before the switch are not sent there. Pick later messages, or a model on this PC.",
                    setup.destination().origin
                ),
            });
        }
        // Images are named, never sent, to the summary model.
        let history: Vec<HistoryMessage> =
            upload_service::expand_history(&self.uploads, &chat, false);
        let _inference = self.game.inference();
        if self.game.status().active() {
            return Err("Game mode is active. Try summarising again when it ends.".into());
        }
        // H11: before each attempt (a retry comes after a wait), the connection must still be
        // the one resolved here and the range must still be allowed by the history choice.
        let allowed = || {
            let Ok(settings) = self.settings.get() else {
                return false;
            };
            if !setup.destination().still_current(&self.settings, &settings) {
                return false;
            }
            let Ok(Some(now)) = self.store.get(chat_id) else {
                return false;
            };
            let at = now.messages().iter().position(|m| m.id() == first_id);
            let (left_out, _) = super::switch::left_out(&now, now.messages(), setup.destination());
            at.is_some_and(|at| at >= left_out)
        };
        let mut reply = self.write_summary(
            &setup,
            &guard.cancel,
            (&chat, &history),
            (first, last),
            limits.effective,
            false,
            &allowed,
        )?;
        reply["firstId"] = json!(first_id);
        reply["lastId"] = json!(last_id);
        Ok(reply)
    }

    #[allow(clippy::too_many_arguments)]
    fn write_summary(
        &self,
        setup: &Setup,
        cancel: &CancelToken,
        (chat, history): (&Chat, &[HistoryMessage]),
        (first, last): (usize, usize),
        effective: u64,
        compact: bool,
        allowed: &dyn Fn() -> bool,
    ) -> Result<Value, String> {
        let transcript = context::transcript(chat.messages(), history, first, last);
        let attachment_chars = chat.messages()[first..=last]
            .iter()
            .zip(&history[first..=last])
            .map(|(message, expanded)| context::expanded_attachment_chars(message, expanded))
            .sum();
        let mut options = setup.options.clone();
        let instructions = if compact {
            options.insert("num_predict".into(), json!(summary_reserve(effective)));
            context::COMPACT_INSTRUCTIONS
        } else {
            context::SUMMARY_INSTRUCTIONS
        };
        let request = self.provider.build_request(&ChatRequestInput {
            model: setup.wire_model().to_owned(),
            history: vec![HistoryMessage {
                role: "user".to_owned(),
                content: transcript,
                images: Vec::new(),
            }],
            system_prompt: Some(instructions.to_owned()),
            think: false,
            supports_thinking: setup.details.thinking,
            options,
            ..ChatRequestInput::default()
        });
        let measured = context::measure(&request, attachment_chars, 0);
        let token_breakdown =
            measured.token_breakdown(&request, 0, 0, 0, 0, 0, context::DEFAULT_CHARS_PER_TOKEN);
        let model_name = setup.details.name.clone();
        self.events.record(
            EventKind::Compaction,
            format!(
                "Summarising messages {}–{} with {model_name}",
                first + 1,
                last + 1
            ),
        );
        let mut text = String::new();
        let provider = setup.destination().provider();
        let _serving = setup
            .destination()
            .is_server_here()
            .then(|| self.game.serving());
        let outcome = provider.chat_stream_attempts(
            cancel,
            &self.config,
            &mut || {
                if !allowed() {
                    return Err(observatory_ollama::OllamaError::new(
                        observatory_ollama::ErrorKind::RequestRefused,
                        "The connection or this chat's history choice changed, so nothing more was sent.",
                    ));
                }
                Ok(provider.wire_bytes(&request))
            },
            &mut |event| {
                if let ChatEvent::TextDelta { text: t } = event {
                    text.push_str(&t);
                }
            },
        );
        for r in &outcome.retries {
            self.events.record(
                EventKind::Retry,
                format!(
                    "A summary request to {model_name} was retried (attempt {})",
                    r.attempt
                ),
            );
        }
        match outcome.reason {
            FinishReason::Cancelled => {
                self.events
                    .record(EventKind::Cancellation, "A summary was stopped");
                return Err("The summary was stopped.".to_owned());
            }
            FinishReason::Failed => {
                let e = outcome.error.as_ref();
                let overflow = e.is_some_and(|e| {
                    matches!(
                        e.kind,
                        observatory_ollama::ErrorKind::ContextOverflow { .. }
                    )
                });
                self.events.record(
                    if overflow {
                        EventKind::ContextOverflow
                    } else {
                        EventKind::Error
                    },
                    format!("A summary by {model_name} failed"),
                );
                let why = e.map_or_else(|| "it failed".to_owned(), |e| e.message.clone());
                return Err(if overflow {
                    format!(
                        "These messages are too long to summarise at once with this model. Pick fewer messages. ({why})"
                    )
                } else {
                    format!("The summary could not be written: {why}")
                });
            }
            FinishReason::Completed | FinishReason::MaxTokens => {}
        }
        let text = text.trim().to_owned();
        if text.is_empty() {
            return Err(
                "The model wrote an empty summary. Try again or pick another model.".to_owned(),
            );
        }
        self.events.record(
            EventKind::Compaction,
            format!(
                "A summary of messages {}–{} was written ({} characters)",
                first + 1,
                last + 1,
                js_len(&text)
            ),
        );
        Ok(json!({
            "text": text,
            "firstIndex": first,
            "lastIndex": last,
            "count": last - first + 1,
            "model": model_name,
            "destination": setup.destination().origin,
            "instructions": instructions,
            "tokenBreakdown": token_breakdown,
            "options": request["options"],
            "promptTokens": outcome.stats.prompt_tokens,
            "outputTokens": outcome.stats.output_tokens,
            "truncatedReply": outcome.reason == FinishReason::MaxTokens,
            "effective": effective,
        }))
    }

    /// Compact with the chat's selected local model and save the derived context atomically.
    pub fn compact_now(&self, chat_id: &str, model: &str) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        let guard = self.claim(chat_id)?;
        let (setup, limits) = self.resolve_model_cancellable(model, &guard.cancel)?;
        if setup.destination().remote {
            return Err("Compact now requires a model on this computer.".into());
        }
        let chat = self
            .store
            .get(chat_id)
            .map_err(store_error)?
            .ok_or(NOT_FOUND)?;
        let history = upload_service::expand_history(&self.uploads, &chat, false);
        let _inference = self.game.inference();
        if self.game.status().active() {
            return Err("Game mode is active. Try compacting again when it ends.".into());
        }
        let range = compact_range(&chat, &history, &context::active(&chat), limits, false)
            .ok_or("No older complete turns fit a compaction request.")?;
        let (chat, _) =
            self.compact_older(&chat, &history, &setup, limits, &guard.cancel, range, false)?;
        Ok(summaries_reply(&chat))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn compact_older(
        &self,
        chat: &Chat,
        history: &[HistoryMessage],
        setup: &Setup,
        limits: observatory_ollama::ContextLimits,
        cancel: &CancelToken,
        (first, last): (usize, usize),
        automatic: bool,
    ) -> Result<(Chat, Value), String> {
        if let Some(reason) = chat.read_only_reason() {
            return Err(reason);
        }
        if setup.destination().remote {
            return Err(
                "Compact now and automatic compaction require a model on this computer.".into(),
            );
        }
        // Local only (checked above): each attempt still needs local models turned on.
        let allowed = || {
            self.settings
                .get()
                .is_ok_and(|settings| setup.destination().still_current(&self.settings, &settings))
        };
        let usage = self.write_summary(
            setup,
            cancel,
            (chat, history),
            (first, last),
            limits.effective,
            true,
            &allowed,
        )?;
        if cancel.is_cancelled() {
            return Err("The summary was stopped.".into());
        }
        if usage["truncatedReply"] == true {
            return Err("The model reached its length limit while writing the summary.".into());
        }
        let text = usage["text"].as_str().unwrap_or_default();
        let span = observatory_ollama::SummarySpan {
            compacted: true,
            first,
            last,
            text: text.to_owned(),
        };
        let before: usize = history[first..=last]
            .iter()
            .map(|m| js_len(&m.content))
            .sum();
        if js_len(text) > MAX_SUMMARY_CHARS || js_len(&span.message_text()) >= before {
            return Err("The model's summary did not make the conversation shorter.".into());
        }
        let ids: Vec<_> = chat.messages()[first..=last]
            .iter()
            .map(Message::id)
            .collect();
        let id = new_message_id();
        let created_at = now_iso();
        let compaction = json!({
            "summaryId": id,
            "automatic": automatic,
            "firstId": ids[0],
            "lastId": ids[ids.len() - 1],
            "count": ids.len(),
            "destination": usage["destination"],
            "promptTokens": usage["promptTokens"],
            "outputTokens": usage["outputTokens"],
            "instructions": usage["instructions"],
            "tokenBreakdown": usage["tokenBreakdown"],
            "options": usage["options"],
        });
        let mut stored = false;
        let updated = self
            .store
            .update(chat.id(), |c| {
                if cancel.is_cancelled() || c.read_only_reason().is_some() {
                    return false;
                }
                let Ok((first, last)) = context::covered_range(c, ids[0], ids[ids.len() - 1])
                else {
                    return false;
                };
                if c.messages()[first..=last]
                    .iter()
                    .map(Message::id)
                    .ne(ids.iter().copied())
                {
                    return false;
                }
                context::add_summary(
                    c,
                    first,
                    last,
                    text,
                    &setup.details.name,
                    &id,
                    &created_at,
                    Some(&compaction),
                );
                c.remove(context::FAILED_COMPACTION);
                stored = true;
                true
            })
            .map_err(store_error)?
            .ok_or(NOT_FOUND)?;
        if !stored {
            return Err(
                "The chat changed or compaction stopped before the summary could be saved.".into(),
            );
        }
        self.events.record(
            EventKind::Compaction,
            format!("Compacted {} older messages; originals kept", ids.len()),
        );
        Ok((updated, compaction))
    }

    /// Saves a reviewed summary of `first_id..=last_id` (whole turns) as derived context.
    /// Returns the chat's summaries. The messages themselves are not touched.
    pub fn summary_save(
        &self,
        chat_id: &str,
        first_id: &str,
        last_id: &str,
        text: &str,
        model: &str,
    ) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        let _guard = self.claim(chat_id)?;
        if !model.is_empty() {
            crate::remote_ollama::check_model_id(model)?;
        }
        let text = text.trim();
        if text.is_empty() {
            return Err("The summary is empty".to_owned());
        }
        if js_len(text) > MAX_SUMMARY_CHARS {
            return Err(format!(
                "The summary is too long (max {MAX_SUMMARY_CHARS} characters)"
            ));
        }
        let mut problem: Option<String> = None;
        let mut range = (0, 0);
        let chat = self
            .store
            .update(chat_id, |c| {
                if let Some(reason) = c.read_only_reason() {
                    problem = Some(reason);
                    return false;
                }
                match context::covered_range(c, first_id, last_id) {
                    Ok((first, last)) => {
                        range = (first, last);
                        context::add_summary(
                            c,
                            first,
                            last,
                            text,
                            model,
                            &new_message_id(),
                            &now_iso(),
                            None,
                        );
                        true
                    }
                    Err(e) => {
                        problem = Some(e);
                        false
                    }
                }
            })
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        if let Some(problem) = problem {
            return Err(problem);
        }
        self.events.record(
            EventKind::Compaction,
            format!(
                "Saved a summary of messages {}–{}: they are no longer sent; the originals are kept",
                range.0 + 1,
                range.1 + 1
            ),
        );
        Ok(summaries_reply(&chat))
    }

    /// Removes a summary (undo): requests send the original messages again.
    pub fn summary_remove(&self, chat_id: &str, summary_id: &str) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        let _guard = self.claim(chat_id)?;
        if !is_valid_message_id(summary_id) {
            return Err("Invalid summary id".to_owned());
        }
        let mut found = false;
        let mut problem: Option<String> = None;
        let chat = self
            .store
            .update(chat_id, |c| {
                if let Some(reason) = c.read_only_reason() {
                    problem = Some(reason);
                    return false;
                }
                let restored = context::active(c)
                    .into_iter()
                    .find(|a| a.summary.id == summary_id && a.summary.compaction.is_some())
                    .map(|a| a.summary.ids);
                found = context::remove_summary(c, summary_id);
                if let Some(ids) = restored {
                    context::protect_restored(c, &ids);
                }
                found
            })
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        if let Some(problem) = problem {
            return Err(problem);
        }
        if !found {
            return Err("That summary is no longer in this chat".to_owned());
        }
        self.events.record(
            EventKind::Compaction,
            "Removed a summary: the original messages are sent again",
        );
        Ok(summaries_reply(&chat))
    }
}

/// `{ summaries: [...all stored], active: [...applied now] }` for the page.
pub(super) fn summaries_reply(chat: &Chat) -> Value {
    json!({
        "summaries": chat.get(SUMMARIES).map_or(json!([]), |v| v.to_serde_json()),
        "active": context::active(chat).iter().map(Active::to_json).collect::<Vec<_>>(),
    })
}

/// Image attachments of the chat's user messages that are sent (not summarised), counted for
/// the estimate without reading them.
fn stored_images(
    chat: &Chat,
    spans: &[observatory_ollama::SummarySpan],
    uploads: &observatory_chats::UploadStore,
) -> usize {
    chat.messages()
        .iter()
        .enumerate()
        .filter(|(i, m)| m.role() == "user" && !spans.iter().any(|s| s.first <= *i && *i <= s.last))
        .flat_map(|(_, m)| m.attachments().iter())
        .filter(|a| {
            a.as_object()
                .and_then(|o| o.get("id"))
                .and_then(|v| v.as_str())
                .and_then(|id| uploads.get(id).ok().flatten())
                .is_some_and(|u| u.kind() == "image")
        })
        .count()
}

/// Adds the draft's files and images to an estimate made from the body (the body already has
/// the draft's text), and recomputes the total and level.
fn add_draft(
    estimate: &mut Value,
    draft_chars: usize,
    file_chars: usize,
    images: usize,
    setup: &crate::settings::service::Setup,
    limits: observatory_ollama::ContextLimits,
    policy: context::ContextPolicy,
) {
    let per = estimate
        .get("charsPerToken")
        .and_then(Value::as_f64)
        .filter(|n| *n > 0.0)
        .unwrap_or(context::DEFAULT_CHARS_PER_TOKEN);
    let extra = (file_chars as f64 / per).ceil() as u64 + images as u64 * context::IMAGE_TOKENS;
    let tokens = estimate.get("tokens").and_then(Value::as_u64).unwrap_or(0) + extra;
    let reserve = context::reserve_tokens(&setup.options, limits.effective, policy);
    if let Some(o) = estimate.as_object_mut() {
        o.insert("tokens".into(), json!(tokens));
        o.insert(
            "level".into(),
            json!(context::level(tokens, reserve, limits.effective, policy)),
        );
        if let Some(parts) = o.get_mut("parts").and_then(Value::as_object_mut) {
            let history = parts.get("history").and_then(Value::as_u64).unwrap_or(0);
            // The draft was measured as conversation text: show it as its own part.
            parts.insert(
                "history".into(),
                json!(history.saturating_sub(draft_chars as u64)),
            );
            parts.insert("draft".into(), json!(draft_chars));
            let attached = parts
                .get("attachments")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            parts.insert("attachments".into(), json!(attached + file_chars as u64));
            parts.insert("images".into(), json!(images));
        }
    }
}

/// The computer the summary dialog would name for `model` (tests: what the page passes).
#[cfg(test)]
fn remote_ollama_shown(svc: &ChatService, model: &str) -> String {
    let settings = svc.settings.get().unwrap();
    match crate::remote_ollama::Destination::from_id(&svc.settings, &settings, &svc.client, model) {
        Ok(d) if d.remote => d.origin,
        _ => "local".to_owned(),
    }
}
