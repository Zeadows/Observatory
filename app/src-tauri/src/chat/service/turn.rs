//! A running reply: `start`, the tool loop (ask, run read-only lookups or skill loads, ask
//! again), the caps on tool calls and reply size, the stored stats, saving and the log line.

use super::request::{Prepared, chars_of_extra};
use super::{ChatService, Sink, TurnGuard, TurnPlan, ask, en_gb, js_len, message_json, summary_of};
use crate::applog;
use crate::chat::context::{self, Active};
use crate::chat::request_record::{self, RequestRecord, Round};
use crate::dev::tools::{self as dev_tools, js_slice};
use crate::events::EventKind;
use crate::settings::service::Setup;
use crate::skills::session::{LOAD_SKILL, MAX_LOADS_PER_REPLY, SkillSession};
use observatory_chats::{AssistantReply, JsonObject, JsonValue, Message, new_message_id, now_iso};
use observatory_ollama::{
    ChatEvent, ContextLimits, ErrorKind, FinishReason, HistoryMessage, MAX_REPLY_BYTES,
    OllamaError, SummarySpan, TurnOutcome, TurnStats, overflow_detail,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Instant;

impl ChatService {
    /// Sends `start` (and any `/name` skill record), then streams and saves the reply on its
    /// own thread. LOCAL's `generate` up to its first request.
    pub(super) fn start_turn(
        self: &Arc<Self>,
        plan: TurnPlan,
        mut sink: Sink,
    ) -> Result<Value, String> {
        let TurnPlan {
            chat,
            setup,
            guard,
            user_message,
            replaced_id,
            mut skills,
            limits,
        } = plan;
        let started_at = now_iso();
        let Prepared {
            history,
            system_prompt,
            base_chars,
            parts,
            active,
            spans,
        } = self.prepare(&chat, &setup, &mut skills, setup.details.vision);
        let summaries: Vec<Value> = active.iter().map(Active::to_json).collect();
        let mut described =
            request_record::describe_messages(&chat, &history, &self.uploads, setup.details.vision);
        request_record::mark_summarised(&mut described, &summaries);
        let record = RequestRecord {
            started_at: started_at.clone(),
            model: setup.details.name.clone(),
            think: setup.details.thinking.then_some(setup.think),
            options: setup.options.clone(),
            mode: if setup.developer { "developer" } else { "chat" }.to_owned(),
            system_text: system_prompt.clone(),
            system_parts: parts,
            system_note: skills.trimmed().map(str::to_owned),
            messages: described,
            // Stored instead of the list above, so the chat file grows linearly (S1a, F1).
            history: Some(request_record::HistoryRef::of(&chat, &history, &spans)),
            context_limit: setup.context_limit,
            vision: setup.details.vision,
            slash: skills.slash.as_ref().map(|s| s.name.clone()),
            summaries,
            ..RequestRecord::default()
        };
        let dev = setup.developer;
        let skill_tool = skills.can_offer_tool();
        let mut run = TurnRun {
            chat_id: chat.id().to_owned(),
            history,
            system_prompt,
            base_chars,
            setup,
            skills,
            record,
            started_at,
            assistant_id: new_message_id(),
            request: Value::Null,
            summaries: spans,
            estimated_tokens: None,
        };
        // Built up front so a refused request fails before streaming.
        run.request = Self::make_request(&run, &[], dev, skill_tool)?;
        run.record.note_tools(&run.request);
        // S5: the pre-send estimate, kept with the record (the truncation check and the next
        // reply's calibration read it).
        let estimate = self.estimate_of(
            &chat,
            &run.history,
            &run.request,
            &active,
            &run.setup,
            limits,
        );
        run.estimated_tokens = estimate.get("tokens").and_then(Value::as_u64);
        run.record.estimate = Some(estimate);

        let start = json!({
            "type": "start",
            "chat": summary_of(&chat),
            "userMessage": user_message.as_ref().map(message_json),
            "replacedId": replaced_id,
            "assistantId": run.assistant_id,
        });
        sink(start.clone());
        for record in &run.skills.records {
            // /name, before the answer.
            sink(json!({ "type": "skill", "skill": record_json(record) }));
        }
        let service = Arc::clone(self);
        std::thread::Builder::new()
            .name("chat-turn".to_owned())
            .spawn(move || service.run_turn(run, guard, sink))
            .map_err(|e| format!("Could not start the reply: {e}"))?;
        Ok(start)
    }

    /// One log line per request: ids, how it ended, timings and token counts. Never the text
    /// of the message or the reply, and for a failure only its kind.
    fn log_turn(
        &self,
        chat_id: &str,
        model: &str,
        wall_ms: u128,
        outcome: &observatory_ollama::TurnOutcome,
    ) {
        let Some(log) = &self.log else { return };
        let s = &outcome.stats;
        let n = |v: Option<u64>| v.map_or_else(|| "-".to_owned(), |v| v.to_string());
        let rate = s
            .decode_tokens_per_sec
            .map_or_else(|| "-".to_owned(), |r| format!("{r:.1}"));
        let mut fields: Vec<(&str, applog::Value)> = vec![
            ("chat", chat_id.into()),
            ("model", model.into()),
            ("finish", format!("{:?}", outcome.reason).into()),
            ("wall_ms", wall_ms.into()),
            ("ttft_ms", n(s.time_to_first_token_ms).into()),
            ("total_ms", n(s.total_ms).into()),
            ("load_ms", n(s.load_ms).into()),
            ("prompt_eval_ms", n(s.prompt_eval_ms).into()),
            ("eval_ms", n(s.eval_ms).into()),
            ("prompt_tokens", n(s.prompt_tokens).into()),
            ("output_tokens", n(s.output_tokens).into()),
            ("tokens_per_sec", rate.into()),
        ];
        // For a failure only its kind, never its message (it can quote the prompt).
        if let Some(e) = &outcome.error {
            fields.push(("error_kind", format!("{:?}", e.kind).into()));
        }
        if outcome.reason == FinishReason::Failed {
            log.warn("chat", "turn", &fields);
        } else {
            log.info("chat", "turn", &fields);
        }
    }

    /// LOCAL's `generate` from the first request: ask, run any read-only lookups or skill loads
    /// the model requests, ask again, until it answers. After the limits it is asked once more
    /// without tools, so it must answer. Then the reply is saved.
    fn run_turn(&self, mut run: TurnRun, guard: TurnGuard, mut sink: Sink) {
        let started = Instant::now();
        let cancel = guard.cancel.clone();
        let mut content = String::new();
        let mut thinking = String::new();
        let mut lookups: Vec<JsonValue> = Vec::new();
        let mut extra: Vec<Value> = Vec::new();
        let mut last_good: Option<TurnStats> = None;
        let mut stopped = false;
        let mut error: Option<String> = None;
        let mut final_reason = FinishReason::Completed;
        let mut final_stats = TurnStats::default();
        // S5: the kind of failure the page can act on (a context overflow), with its detail.
        let mut failure: Option<(&str, Value)> = None;
        let with_tools = run.request.get("tools").is_some();
        let max_lookups = usize::try_from(run.setup.max_lookups).unwrap_or(usize::MAX);
        // Security review 2026-12-09: every tool call counts, unknown and refused ones too.
        let max_calls = max_tool_calls_per_reply(max_lookups);
        let mut calls_used = 0usize;
        let mut current = std::mem::take(&mut run.request);

        for round_no in 0usize.. {
            let round_started = Instant::now();
            let mut round = Round {
                tools_offered: current
                    .get("tools")
                    .and_then(Value::as_array)
                    .map(|t| request_record::tool_names(t))
                    .unwrap_or_default(),
                extra_messages: extra.len(),
                ..Round::default()
            };
            let mut calls: Vec<(String, Value)> = Vec::new();
            let outcome = self
                .client
                .stream_chat(&current, &cancel, &self.config, |event| match &event {
                    // One turn for the page, however many requests it takes.
                    ChatEvent::TurnStarted if round_no > 0 => {}
                    ChatEvent::TurnFinished { .. } => {}
                    ChatEvent::ToolCall { name, arguments } => {
                        calls.push((name.clone(), arguments.clone()));
                    }
                    _ => {
                        match &event {
                            ChatEvent::TextDelta { text } => content.push_str(text),
                            ChatEvent::ReasoningDelta { text } => thinking.push_str(text),
                            _ => {}
                        }
                        sink(serde_json::to_value(&event).unwrap_or(Value::Null));
                    }
                });
            self.log_turn(
                &run.chat_id,
                &run.setup.details.name,
                round_started.elapsed().as_millis(),
                &outcome,
            );
            round.ms = millis(round_started);
            round.stats = Some(outcome.stats.clone());
            round.finish = Some(outcome.reason);
            round.retries = outcome.retries.clone();
            // S5: the event log, and the truncation backstop on the first request.
            self.note_round(&run, &outcome);
            if round_no == 0
                && let Some(flag) = self.truncation_check(&run, &outcome)
            {
                run.record.possible_truncation = Some(flag);
            }
            if let Some(e) = &outcome.error {
                failure = overflow_detail(e).map(|detail| ("context_overflow", detail));
            }
            // Security review 2026-12-09: capped before anything is recorded or run.
            let dropped = limit_tool_calls(&mut calls, &mut calls_used, max_calls);
            round.tool_calls = calls
                .iter()
                .map(|(n, a)| request_record::call_value(n, a))
                .collect();
            if dropped > 0 {
                round.results.push(dropped_calls_result(dropped));
            }
            final_reason = outcome.reason;
            final_stats = outcome.stats.clone();
            match outcome.reason {
                FinishReason::Completed | FinishReason::MaxTokens => {
                    last_good = Some(outcome.stats.clone());
                }
                FinishReason::Cancelled => stopped = true,
                FinishReason::Failed => {
                    error = Some(failure_text(
                        outcome.error.as_ref(),
                        run.setup.context_limit,
                    ));
                }
            }
            // Security review 2026-12-09: the whole reply's text is capped too.
            if !stopped && error.is_none() && content.len() + thinking.len() > MAX_REPLY_BYTES {
                error = Some(reply_too_long());
                final_reason = FinishReason::Failed;
            }
            if stopped || error.is_some() {
                run.record.rounds.push(round);
                break;
            }
            if !with_tools || calls.is_empty() || round_no > max_lookups + MAX_LOADS_PER_REPLY {
                run.record.rounds.push(round);
                break;
            }

            let offered = round.tools_offered.clone();
            let calls: Vec<(String, Value)> = calls
                .into_iter()
                .map(|(name, args)| (name, parse_arguments(args)))
                .collect();
            // Only tools offered in THIS request are answered; anything else is refused.
            let known: Vec<&(String, Value)> = calls
                .iter()
                .filter(|(name, _)| offered.contains(name))
                .collect();
            if !known.is_empty() {
                extra.push(json!({
                    "role": "assistant",
                    "content": "",
                    "tool_calls": known.iter().map(|(name, args)| json!({ "function": { "name": name, "arguments": args } })).collect::<Vec<_>>(),
                }));
            }
            let known_count = known.len();
            let skill_offered = offered.iter().any(|n| n == LOAD_SKILL);
            for (name, args) in &calls {
                if name == LOAD_SKILL {
                    // Never a file read: a name from the list in, that skill's text out.
                    let answer = if skill_offered {
                        run.skills.load_by_tool(args)
                    } else {
                        run.skills.refuse_tool(args, SKILL_NOT_OFFERED)
                    };
                    sink(json!({ "type": "skill", "skill": record_json(&answer.record) }));
                    let skill_name = answer
                        .record
                        .get("name")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("?")
                        .to_owned();
                    let status = answer
                        .record
                        .get("status")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("refused")
                        .to_owned();
                    round.results.push(request_record::result_value(
                        LOAD_SKILL,
                        ("skill", &skill_name),
                        &status,
                        &answer.output,
                    ));
                    if skill_offered {
                        extra.push(json!({ "role": "tool", "tool_name": LOAD_SKILL, "content": answer.output }));
                    }
                    continue;
                }
                if !run.setup.developer {
                    continue; // chat mode never runs a file tool, whatever the model asks for
                }
                let id = new_message_id();
                let is_tool = dev_tools::TOOL_NAMES.contains(&name.as_str());
                let is_known = is_tool && offered.contains(name);
                // Security review 2026-12-09: unknown names count against the limit as well.
                let output = if (is_tool && !is_known) || lookups.len() >= max_lookups {
                    // Over the limit, or not offered in this request: never run.
                    let text = format!(
                        "Lookup limit reached ({} per reply). Answer now with what you have.",
                        run.setup.max_lookups
                    );
                    round.results.push(request_record::result_value(
                        name,
                        ("limit", "not run"),
                        "not run",
                        &text,
                    ));
                    text
                } else if let Some(refusal) = (is_known && run.setup.ask_lookups)
                    .then(|| self.ask_lookup(&run.chat_id, &id, name, args, &cancel, &mut sink))
                    .flatten()
                {
                    // "Ask before each lookup": not allowed, no answer in time, or stopped.
                    let lookup = ask::refused_lookup(&id, name, args, &refusal);
                    sink(json!({ "type": "lookup", "lookup": record_json(&lookup) }));
                    round.results.push(request_record::result_value(
                        name,
                        ("lookupId", &id),
                        "refused",
                        refusal.output,
                    ));
                    lookups.push(JsonValue::Object(lookup));
                    refusal.output.to_owned()
                } else {
                    if is_known {
                        let mut running = JsonObject::new();
                        running.insert("id", id.as_str());
                        running.insert("tool", name.as_str());
                        running.insert("args", JsonValue::from(args.clone()));
                        running.insert("status", "running");
                        sink(json!({ "type": "lookup", "lookup": record_json(&running) }));
                    }
                    // Unknown names come back refused.
                    let result =
                        dev_tools::run_tool_cancellable(&run.setup.folders, name, args, &cancel);
                    let output = result
                        .get("output")
                        .and_then(JsonValue::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let mut lookup = JsonObject::new();
                    lookup.insert("id", id.as_str());
                    for (k, v) in result.iter() {
                        if k == "output" {
                            lookup.insert("output", js_slice(&output, LOOKUP_OUTPUT_MAX));
                        } else {
                            lookup.insert(k, v.clone());
                        }
                    }
                    lookup.insert("status", "done");
                    sink(json!({ "type": "lookup", "lookup": record_json(&lookup) }));
                    let ok = result.get("ok").and_then(JsonValue::as_bool) == Some(true);
                    round.results.push(request_record::result_value(
                        name,
                        ("lookupId", &id),
                        if ok { "done" } else { "refused" },
                        &output,
                    ));
                    lookups.push(JsonValue::Object(lookup));
                    output
                };
                if cancel.is_cancelled() {
                    stopped = true;
                    break;
                }
                if is_known {
                    extra.push(json!({ "role": "tool", "tool_name": name, "content": output }));
                }
            }
            run.record.rounds.push(round);
            if stopped || cancel.is_cancelled() {
                stopped = true;
                final_reason = FinishReason::Cancelled;
                final_stats = TurnStats::default();
                break;
            }
            // Tool results count against the skills budget for any further load.
            run.skills
                .set_prompt_chars(run.base_chars + chars_of_extra(&extra));
            // At the limits, or if it only asked for tools it wasn't offered: one last answer,
            // no tools.
            let dev_next = run.setup.developer && known_count > 0 && lookups.len() < max_lookups;
            let skill_next = known_count > 0 && run.skills.can_offer_tool();
            match Self::make_request(&run, &extra, dev_next, skill_next) {
                Ok(next) => {
                    run.record.note_tools(&next);
                    current = next;
                }
                Err(e) => {
                    error = Some(e);
                    final_reason = FinishReason::Failed;
                    break;
                }
            }
            if !content.is_empty() && !content.ends_with('\n') {
                content.push_str("\n\n");
                sink(json!({ "type": "text_delta", "text": "\n\n" }));
            }
        }
        sink(
            serde_json::to_value(ChatEvent::TurnFinished {
                reason: final_reason,
                stats: final_stats,
            })
            .unwrap_or(Value::Null),
        );
        run.record.total_ms = millis(started);
        run.record.extra = extra;

        // As LOCAL: the last successful request's stats (they stay after a later stop or
        // failure); a stop keeps the partial text.
        let setup = run.setup;
        let details = setup.details;
        let skills = run.skills;
        let skill_cost = (skills.active() || !skills.records.is_empty())
            .then(|| JsonValue::Object(skills.cost()));
        let mut extra_stats = last_good
            .as_ref()
            .map(extra_stats_object)
            .unwrap_or_default();
        // S5: the reply's stats say when its prompt looked truncated (and by how much).
        if let Some(flag) = &run.record.possible_truncation {
            extra_stats.insert("possibleTruncation", JsonValue::from(flag.clone()));
        }
        if stopped {
            self.events.record(
                EventKind::Cancellation,
                format!("A reply from {} was stopped", details.name),
            );
        }
        let mut message = Message::assistant(AssistantReply {
            id: run.assistant_id,
            content,
            thinking,
            model: details.name.clone(),
            think: if details.thinking {
                JsonValue::Bool(setup.think)
            } else {
                JsonValue::Null
            },
            created_at: run.started_at,
            stopped,
            error,
            stats: last_good.as_ref().map(stats_object),
            context_limit: setup.context_limit,
            extra_stats,
            developer: setup.developer,
            lookups,
            skills: skills.records.into_iter().map(JsonValue::Object).collect(),
            skill_cost,
        });
        // S5: what the page needs to offer the overflow actions (additive keys).
        if let Some((kind, detail)) = failure {
            message.set("errorKind", kind);
            message.set("errorDetail", JsonValue::from(detail));
        }
        // The compact record (S1a): "What was sent" rebuilds the message list on demand.
        message.set("request", JsonValue::from(run.record.to_stored_value()));
        let to_save = message.clone();
        let saved = self.store.update(&run.chat_id, move |c| {
            c.messages_mut().push(to_save);
            c.set_model(&details.name);
            true
        });
        // The reply is on disk: the chat is free for the next turn before the UI hears so.
        drop(guard);
        match saved {
            Ok(Some(chat)) => sink(json!({
                "type": "saved",
                "message": message_json(&message),
                "chat": summary_of(&chat),
            })),
            // Deleted while the reply was being written: there is nothing to save it into.
            Ok(None) => {}
            Err(e) => {
                let text = format!("Could not save the reply in chat {}: {e}", run.chat_id);
                eprintln!("{text}");
                if let Some(log) = &self.log {
                    log.error(
                        "chat",
                        "reply not saved",
                        &[
                            ("chat", run.chat_id.as_str().into()),
                            ("error", applog::text(&e)),
                        ],
                    );
                }
                // The page keeps the reply it has and shows why it was not saved (S1a; it
                // used to wait and then say only "interrupted").
                sink(json!({
                    "type": "save_failed",
                    "reason": save_failed_reason(&e),
                    "message": message_json(&message),
                }));
            }
        }
    }
}

/// Everything a running reply needs (LOCAL's `generate` locals).
pub(super) struct TurnRun {
    pub(super) chat_id: String,
    /// The conversation as sent (the model's copy).
    pub(super) history: Vec<HistoryMessage>,
    pub(super) system_prompt: String,
    /// The chat plus the system prompt without skills, for the skills budget.
    pub(super) base_chars: usize,
    pub(super) setup: Setup,
    pub(super) skills: SkillSession,
    pub(super) record: RequestRecord,
    pub(super) started_at: String,
    pub(super) assistant_id: String,
    /// The first request (built before `start`, so a refused one fails first).
    pub(super) request: Value,
    /// S5: summaries sent in place of the messages they cover.
    pub(super) summaries: Vec<SummarySpan>,
    /// S5: the pre-send estimate of the first request, in tokens.
    pub(super) estimated_tokens: Option<u64>,
}

impl ChatService {
    /// S5: the event log's view of one finished request (no content: model names, timings,
    /// counts and error kinds only).
    fn note_round(&self, run: &TurnRun, outcome: &TurnOutcome) {
        let model = &run.setup.details.name;
        for r in &outcome.retries {
            self.events.record(
                EventKind::Retry,
                format!(
                    "Attempt {} for {model} failed ({}); retried after {:.1} s",
                    r.attempt,
                    retry_reason(&r.error),
                    r.waited_ms as f64 / 1000.0
                ),
            );
        }
        if let Some(ms) = outcome
            .stats
            .load_ms
            .filter(|ms| *ms >= MODEL_LOAD_EVENT_MS)
        {
            self.events.record(
                EventKind::ModelLoad,
                format!(
                    "{model} was loaded for a reply ({:.1} s)",
                    ms as f64 / 1000.0
                ),
            );
        }
        match outcome.error.as_ref().map(|e| e.kind) {
            Some(ErrorKind::ContextOverflow { needed, available }) => {
                let n = |v: Option<u64>| v.map_or_else(|| "?".to_owned(), en_gb);
                self.events.record(
                    EventKind::ContextOverflow,
                    format!(
                        "Ollama refused a request to {model}: about {} tokens for a context of {}",
                        n(needed),
                        n(available)
                    ),
                );
            }
            Some(kind) => {
                self.events.record(
                    EventKind::Error,
                    format!("A reply from {model} failed ({})", error_kind_text(kind)),
                );
            }
            None => {}
        }
    }

    /// S5: `{estimated, evaluated, gapPct}` when Ollama evaluated far fewer prompt tokens than
    /// the pre-send estimate (the backstop for an Ollama that ignores `truncate: false`).
    fn truncation_check(&self, run: &TurnRun, outcome: &TurnOutcome) -> Option<Value> {
        let estimated = run.estimated_tokens?;
        let evaluated = outcome.stats.prompt_tokens?;
        if !context::possible_truncation(estimated, evaluated, self.policy) {
            return None;
        }
        self.events.record(
            EventKind::PossibleTruncation,
            format!(
                "{} evaluated {} prompt tokens where about {} were estimated: part of the prompt may be missing",
                run.setup.details.name,
                en_gb(evaluated),
                en_gb(estimated)
            ),
        );
        Some(json!({
            "estimated": estimated,
            "evaluated": evaluated,
            "gapPct": self.policy.truncation_gap_pct,
        }))
    }

    /// S5: the pre-send estimate of `request` for `chat` (as sent: `history` with `active`
    /// summaries), with the effective context and the reply allowance. Labelled an estimate.
    pub(super) fn estimate_of(
        &self,
        chat: &observatory_chats::Chat,
        history: &[HistoryMessage],
        request: &Value,
        active: &[Active],
        setup: &Setup,
        limits: ContextLimits,
    ) -> Value {
        let spans = context::spans(active);
        let summary_chars: usize = spans.iter().map(|s| js_len(&s.message_text())).sum();
        let measured = context::measure(
            request,
            context::attachment_chars(chat, history, &spans),
            summary_chars,
        );
        let calibration = context::calibration(chat);
        let tokens = measured.tokens(calibration);
        let reserve = context::reserve_tokens(&setup.options, limits.effective, self.policy);
        json!({
            "tokens": tokens,
            "chars": measured.chars(),
            "fixedTokens": measured.fixed_tokens(),
            "parts": measured.to_json(),
            "method": calibration.method,
            "charsPerToken": js_number((calibration.chars_per_token * 100.0).round() / 100.0),
            "reserve": reserve,
            "effective": limits.effective,
            "source": limits.source,
            "trained": limits.trained,
            "level": context::level(tokens, reserve, limits.effective, self.policy),
        })
    }
}

/// A number as JavaScript writes it: whole numbers without a fraction, so the `saved` event
/// and the message read back from disk are the same value.
fn js_number(n: f64) -> Value {
    if n.fract() == 0.0 && (0.0..1e15).contains(&n) {
        json!(n as u64)
    } else {
        json!(n)
    }
}

/// Ollama's `load_duration` from which a reply counts as having loaded the model (a warm model
/// reports a few milliseconds).
const MODEL_LOAD_EVENT_MS: u64 = 1000;

/// A retried error in a few words (the event log never quotes an error's own text).
fn retry_reason(error: &str) -> &'static str {
    let lower = error.to_ascii_lowercase();
    if lower.contains("not running") {
        "Ollama not answering"
    } else if lower.contains("too long") || lower.contains("in time") {
        "no answer in time"
    } else {
        "Ollama busy"
    }
}

/// An error kind in a few words, for the event log.
fn error_kind_text(kind: ErrorKind) -> String {
    match kind {
        ErrorKind::NotRunning => "Ollama not running".to_owned(),
        ErrorKind::Timeout => "timed out".to_owned(),
        ErrorKind::Http(status) => format!("Ollama answered HTTP {status}"),
        ErrorKind::Protocol => "unreadable reply".to_owned(),
        ErrorKind::Cloud => "cloud model refused".to_owned(),
        ErrorKind::NotLoopback => "address refused".to_owned(),
        ErrorKind::Cancelled => "cancelled".to_owned(),
        ErrorKind::ContextOverflow { .. } => "context overflow".to_owned(),
        ErrorKind::Io => "connection problem".to_owned(),
    }
}

/// What `load_skill` answers when it was not offered in the request the model answered.
pub const SKILL_NOT_OFFERED: &str =
    "load_skill was not offered for this request (skill limit or budget reached, or skills off)";
/// How much of a lookup's output the reply keeps.
pub const LOOKUP_OUTPUT_MAX: usize = 20_000;

/// Why a finished reply could not be saved, in plain words for the page (`save_failed`).
pub(super) fn save_failed_reason(e: &observatory_chats::ChatError) -> String {
    use observatory_chats::ChatError;
    use std::io::ErrorKind;
    let why = match e {
        ChatError::Io { source, .. } => match source.kind() {
            ErrorKind::StorageFull => format!(
                "the disk is full ({source}). Free some space, then copy the reply or send the message again."
            ),
            ErrorKind::PermissionDenied => format!(
                "Windows refused to write the chat file ({source}). Another program may be holding it, or the folder may be read-only."
            ),
            _ => source.to_string(),
        },
        other => other.to_string(),
    };
    format!("This reply could not be saved: {why}")
}

pub(super) fn millis(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub(super) fn record_json(o: &JsonObject) -> Value {
    JsonValue::Object(o.clone()).to_serde_json()
}

// ---- tool-call limits (security review 2026-12-09) ------------------------------------------

/// The most tool calls taken from one model response; the rest are dropped before anything is
/// recorded or run.
pub const MAX_TOOL_CALLS_PER_RESPONSE: usize = 10;
/// Extra calls one reply may make beyond its lookups and skill loads (unknown or refused names
/// included), before every further call is dropped.
const TOOL_CALL_SLACK: usize = 10;
/// The longest tool name kept (UTF-16 units).
const TOOL_NAME_MAX: usize = 64;
/// The largest tool-call arguments kept, as JSON text; bigger ones are replaced by a note.
const TOOL_ARGS_MAX_BYTES: usize = 8 * 1024;

/// How many tool calls one reply may make in all.
pub(super) fn max_tool_calls_per_reply(max_lookups: usize) -> usize {
    max_lookups
        .saturating_add(MAX_LOADS_PER_REPLY)
        .saturating_add(TOOL_CALL_SLACK)
}

/// Caps one response's tool calls: at most [`MAX_TOOL_CALLS_PER_RESPONSE`], and no more than
/// are left of the reply's `max_total` (`used` counts the calls taken so far, unknown and
/// refused ones too). Names and arguments are cut to size. Returns how many were dropped.
pub(crate) fn limit_tool_calls(
    calls: &mut Vec<(String, Value)>,
    used: &mut usize,
    max_total: usize,
) -> usize {
    let left = max_total.saturating_sub(*used);
    let keep = calls.len().min(MAX_TOOL_CALLS_PER_RESPONSE).min(left);
    let dropped = calls.len() - keep;
    calls.truncate(keep);
    *used += keep;
    for (name, args) in calls.iter_mut() {
        if js_len(name) > TOOL_NAME_MAX {
            *name = js_slice(name, TOOL_NAME_MAX);
        }
        let size = match &*args {
            Value::String(s) => s.len(),
            other => serde_json::to_string(other).map_or(usize::MAX, |t| t.len()),
        };
        if size > TOOL_ARGS_MAX_BYTES {
            *args = json!({ "note": format!("arguments left out: {size} bytes, over the limit") });
        }
    }
    dropped
}

/// The request record's line for calls dropped by [`limit_tool_calls`].
pub(super) fn dropped_calls_result(dropped: usize) -> Value {
    request_record::result_value(
        "(tool calls)",
        ("limit", "not run"),
        "not run",
        &format!("{dropped} more tool calls were dropped: over the limit for one reply"),
    )
}

/// The error when a reply's text and reasoning pass [`MAX_REPLY_BYTES`] across its requests.
pub(super) fn reply_too_long() -> String {
    format!(
        "The reply was stopped: it passed {} MB of text, more than any real answer.",
        MAX_REPLY_BYTES / (1024 * 1024)
    )
}

/// A tool call's arguments: an object, or JSON text holding one (else `{}`), as LOCAL.
pub(super) fn parse_arguments(args: Value) -> Value {
    match args {
        Value::Null => json!({}),
        Value::String(s) => serde_json::from_str(&s).unwrap_or_else(|_| json!({})),
        other => other,
    }
}

/// LOCAL's stored stats: its `streamChat` keys, in its order (`contextLimit` is added when the
/// message is built).
pub fn stats_object(stats: &TurnStats) -> JsonObject {
    let mut o = JsonObject::new();
    o.insert("doneReason", stats.done_reason.clone());
    o.insert("promptTokens", stats.prompt_tokens);
    o.insert("outputTokens", stats.output_tokens);
    o.insert("totalMs", stats.total_ms);
    o.insert("evalMs", stats.eval_ms);
    o
}

/// Observatory's own measurements, stored after LOCAL's keys (and after `contextLimit`).
/// Speed is rounded to 0.01 tokens per second.
pub fn extra_stats_object(stats: &TurnStats) -> JsonObject {
    let mut o = JsonObject::new();
    o.insert("timeToFirstTokenMs", stats.time_to_first_token_ms);
    // Written as JavaScript would: a whole number without a fraction, so the reply in the
    // `saved` event and the one read back from disk are the same value.
    let rate = stats
        .decode_tokens_per_sec
        .map(|r| (r * 100.0).round() / 100.0)
        .map(|r| {
            if r.fract() == 0.0 && r < 1e15 {
                JsonValue::from(r as u64)
            } else {
                JsonValue::from(r)
            }
        });
    o.insert("decodeTokensPerSec", rate);
    o.insert("loadMs", stats.load_ms);
    o.insert("promptEvalMs", stats.prompt_eval_ms);
    o
}

/// The stored error for a failed reply, with LOCAL's wording for an over-long chat.
pub(super) fn failure_text(error: Option<&OllamaError>, context_limit: Option<u64>) -> String {
    // S5: a typed overflow carries its plain-English text and token counts. Without counts
    // (Ollama's older wording) LOCAL's text below is kept.
    if let Some(e) = error
        && let ErrorKind::ContextOverflow { needed, available } = e.kind
        && (needed.is_some() || available.is_some())
    {
        return e.message.clone();
    }
    let message = error.map(|e| e.message.as_str()).unwrap_or_default();
    if message
        .to_lowercase()
        .contains("longer than the context length")
        || error.is_some_and(|e| matches!(e.kind, ErrorKind::ContextOverflow { .. }))
    {
        let limit = context_limit
            .map(|n| format!(" ({} tokens)", en_gb(n)))
            .unwrap_or_default();
        return format!(
            "This is too long for the model's memory{limit}. Attach a smaller file or just the \
             pages you need, or start a new chat. A long book needs to be split into parts."
        );
    }
    if message.is_empty() {
        "Something went wrong".to_owned()
    } else {
        message.to_owned()
    }
}
