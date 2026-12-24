//! "What was sent" (principle 9, new beyond LOCAL): a compact record of the request behind one
//! reply, stored on the assistant message under the extra key `request` and shown by the
//! reply's "What was sent" view.
//!
//! It holds the exact system prompt and what it was built from, which messages were included
//! (and which were skipped or changed, and why), the options, thinking and tools offered, each
//! tool round (the calls and what each result was) and the timings.
//!
//! It never holds file bytes or image data: an attachment is referred to by id and name, and a
//! text attachment only by its length and its first [`HEAD_CHARS`] characters. A lookup's or a
//! skill's result is referred to by the lookup id or the skill name (the reply already keeps
//! them). The whole record is capped at [`MAX_RECORD_BYTES`]; when it would be bigger, the
//! largest parts are shortened and the record says so in `trimmed`.
//!
//! **Stored compactly (S1a, review 04 F1).** Listing every earlier message in every reply made
//! a chat file grow with the square of its length (unreadable at about 900 messages). The
//! record kept *in the chat file* ([`RequestRecord::to_stored_value`]) therefore holds, instead
//! of `messages`, a `history` reference: how many messages came before the reply, a
//! fingerprint of exactly what was sent for them, and only the messages new in this turn
//! (`listed`, each with its `index`). "What was sent" rebuilds the full list on demand from
//! the chat (`request_body.rs`) and checks it against the fingerprint. The `saved` event
//! carries exactly the stored message, so the page fetches the list the same way. Records
//! written before S1a keep their `messages` list and are read as they are.
//!
//! **S5 additions** (all additive keys): `estimate` (the pre-send token estimate, its parts,
//! the effective context and the reply allowance), `summaries` (each summary sent in place of
//! older messages, with its text, so the request can be rebuilt after an undo), each round's
//! `retries`, and `possibleTruncation` when Ollama evaluated far fewer tokens than estimated.

use crate::chat::service::js_len;
use crate::dev::tools::js_slice;
use observatory_chats::{Chat, JsonValue, Message, UploadStore};
use observatory_ollama::{FinishReason, HistoryMessage, RetryRecord, SummarySpan, TurnStats};
use serde_json::{Map, Value, json};

pub const VERSION: u64 = 1;
/// The most a record may take in the chat file.
pub const MAX_RECORD_BYTES: usize = 256 * 1024;
/// How much of a text attachment or tool result the record keeps.
pub const HEAD_CHARS: usize = 200;

/// One request round: what was offered, what the model asked for, what it got back.
#[derive(Clone, Debug, Default)]
pub struct Round {
    pub tools_offered: Vec<String>,
    pub tool_calls: Vec<Value>,
    pub results: Vec<Value>,
    pub ms: u64,
    pub stats: Option<TurnStats>,
    pub finish: Option<FinishReason>,
    /// Extra messages (earlier rounds' calls and results) sent with this round.
    pub extra_messages: usize,
    /// S5: attempts that failed temporarily before this round's stream started.
    pub retries: Vec<RetryRecord>,
    /// S2b: the permission engine's decision for each tool call of this round (the rule that
    /// made it, the profile, the scope folders and the limits; never file contents).
    pub permissions: Vec<Value>,
    /// H1: this request's thinking switch, in Developer mode (a tool profile may think on
    /// some requests only). `None` elsewhere, so other records are unchanged.
    pub think: Option<bool>,
    pub think_level: Option<String>,
    pub peer_ip: Option<std::net::IpAddr>,
    pub approved_peer_ip: Option<std::net::IpAddr>,
    pub stable_prefix: Option<bool>,
    pub workspace_context_removed: bool,
    pub workspace_context_attempts: Vec<(u32, bool)>,
    /// Review (2026-12-17): how far this round's request got, and how many of its attempts
    /// Ollama answered (a retried "busy" answer is one more). `None` in records made before.
    pub delivery: Option<(observatory_ollama::Delivery, usize)>,
    pub token_breakdown: Option<Value>,
    pub(super) retired: Vec<super::context::Retirement>,
    pub context_full: bool,
    /// S15 (replay): how long the reply's text and thinking were when this request ended, in
    /// JavaScript string units. `None` when the reply was one request with no tools offered.
    pub ended_at: Option<(usize, usize)>,
}

impl Round {
    fn to_value(&self) -> Value {
        let s = self.stats.clone().unwrap_or_default();
        let mut v = json!({
            "toolsOffered": self.tools_offered,
            "extraMessages": self.extra_messages,
            "toolCalls": self.tool_calls,
            "results": self.results,
            "ms": self.ms,
            "firstTokenMs": s.time_to_first_token_ms,
            "loadMs": s.load_ms,
            "promptTokens": s.prompt_tokens,
            "outputTokens": s.output_tokens,
            "finish": self.finish.map(finish_text),
            // What came back, as Ollama reported it.
            "doneReason": s.done_reason,
            "promptEvalMs": s.prompt_eval_ms,
            "evalMs": s.eval_ms,
            "ollamaTotalMs": s.total_ms,
            // S5 (D16): each retried attempt, oldest first ([] when the first one got through).
            "retries": self.retries.iter().map(|r| json!({
                "attempt": r.attempt,
                "error": js_slice(&r.error, HEAD_CHARS),
                "waitedMs": r.waited_ms,
            })).collect::<Vec<_>>(),
        });
        // Only when the round had tool calls, so records without any are unchanged.
        if !self.permissions.is_empty()
            && let Some(o) = v.as_object_mut()
        {
            o.insert("permissions".into(), Value::Array(self.permissions.clone()));
        }
        // Only a compatible server says how much of the prompt it took from its cache.
        if let Some(cached) = s.cached_tokens {
            v["cachedTokens"] = json!(cached);
        }
        if let Some(ip) = self.peer_ip {
            v["peerIp"] = json!(ip);
        }
        if let Some(ip) = self.approved_peer_ip {
            v["approvedPeerIp"] = json!(ip);
        }
        if let Some(level) = &self.think_level {
            v["think"] = json!(level);
        }
        if let Some(kept) = self.stable_prefix {
            v["stablePrefix"] = json!(kept);
        }
        if let Some(breakdown) = &self.token_breakdown {
            v["tokenBreakdown"] = breakdown.clone();
        }
        if !self.retired.is_empty() {
            v["retired"] = json!(self.retired);
        }
        if self.context_full {
            v["finish"] = json!("context full");
        }
        if self.workspace_context_removed {
            v["workspaceContextRemoved"] = json!(true);
        }
        if !self.workspace_context_attempts.is_empty() {
            v["workspaceContextAttempts"] = json!(
                self.workspace_context_attempts
                    .iter()
                    .map(|(attempt, included)| json!({"attempt": attempt, "included": included}))
                    .collect::<Vec<_>>()
            );
        }
        if let (Some(think), Some(o)) = (self.think, v.as_object_mut()) {
            o.insert("think".into(), Value::Bool(think));
        }
        if let Some((text, thinking)) = self.ended_at {
            v["textTo"] = json!(text);
            v["thinkingTo"] = json!(thinking);
        }
        if let Some((delivery, answered)) = self.delivery {
            v["delivery"] = json!(delivery.id());
            v["answeredAttempts"] = json!(answered);
        }
        v
    }
}

fn finish_text(f: FinishReason) -> &'static str {
    match f {
        FinishReason::Completed => "completed",
        FinishReason::MaxTokens => "length limit",
        FinishReason::Cancelled => "stopped",
        FinishReason::Failed => "failed",
    }
}

/// A tool call as the model sent it (arguments only; they are short).
pub fn call_value(name: &str, args: &Value) -> Value {
    json!({ "name": js_slice(name, 60), "args": args })
}

/// A tool result: how long it was and how it starts. `reference` is `lookupId` or `skill`.
pub fn result_value(tool: &str, reference: (&str, &str), status: &str, output: &str) -> Value {
    let mut o = Map::new();
    o.insert("tool".into(), Value::from(tool));
    o.insert(reference.0.into(), Value::from(reference.1));
    o.insert("status".into(), Value::from(status));
    o.insert("chars".into(), Value::from(js_len(output)));
    o.insert("head".into(), Value::from(js_slice(output, HEAD_CHARS)));
    Value::Object(o)
}

/// The tools offered in a request, by name (with `load_skill`'s list of names).
pub fn tool_names(tools: &[Value]) -> Vec<String> {
    tools
        .iter()
        .filter_map(|t| t.pointer("/function/name").and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}

/// Whether a message was left out of the request (another role, or an empty reply).
fn is_skipped(m: &Message, h: &HistoryMessage) -> bool {
    (m.role() != "user" && m.role() != "assistant")
        || (m.role() == "assistant" && h.content.is_empty())
        || is_withheld(h)
}

/// Review step 1: left out because it was written for another machine.
fn is_withheld(h: &HistoryMessage) -> bool {
    use crate::chat::service::switch::{WITHHELD, WITHHELD_QUICK};
    h.role == WITHHELD || h.role == WITHHELD_QUICK
}

/// Marks the first `count` messages of a rebuilt history as left out, as the reply did.
pub fn mark_withheld(history: &mut [HistoryMessage], record: &Value) {
    let count = record
        .pointer("/historyChoice/withheld")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    use crate::chat::service::switch::{QUICK_CHOICE, WITHHELD, WITHHELD_QUICK};
    let quick = record
        .pointer("/historyChoice/choice")
        .and_then(Value::as_str)
        == Some(QUICK_CHOICE);
    for h in history.iter_mut().take(count) {
        h.role = if quick { WITHHELD_QUICK } else { WITHHELD }.to_owned();
        h.content.clear();
        h.images.clear();
    }
}

/// A fingerprint of exactly what was sent for `messages` (zipped with their expanded copies
/// `history`): each message's id, role, and either "left out" or the text sent and how many
/// images went with it. 64-bit FNV-1a: it detects change, it is not a security check.
///
/// S5: a message covered by one of `spans` (a summary sent in its place) counts as
/// "summarised", and each summary's text counts once, at its first message. With no summaries
/// the result is what it was before S5, so older records still match.
pub fn fingerprint_with(
    messages: &[Message],
    history: &[HistoryMessage],
    spans: &[SummarySpan],
) -> String {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h = OFFSET;
    let mut feed = |bytes: &[u8]| {
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(PRIME);
        }
    };
    for (i, (m, sent)) in messages.iter().zip(history).enumerate() {
        feed(m.id().as_bytes());
        feed(&[0x1f]);
        feed(m.role().as_bytes());
        feed(&[0x1f]);
        if let Some(span) = spans.iter().find(|s| s.first <= i && i <= s.last) {
            feed(b"S");
            if i == span.first {
                feed(&[0x1f]);
                if span.compacted {
                    feed(span.message_text().as_bytes());
                } else {
                    feed(span.text.as_bytes());
                }
            }
        } else if is_skipped(m, sent) {
            feed(b"-");
        } else {
            feed(sent.content.as_bytes());
            feed(&[0x1f]);
            feed(sent.images.len().to_string().as_bytes());
        }
        feed(&[0x1e]);
    }
    format!("fnv1a64:{h:016x}")
}

/// What a stored record keeps of the conversation before the reply (see the module docs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryRef {
    /// How many messages came before the reply.
    pub count: usize,
    /// [`fingerprint`] of them, as sent.
    pub fingerprint: String,
    /// The first message new in this turn (after the last reply); from here on, messages are
    /// listed in full in the stored record.
    pub tail_start: usize,
}

impl HistoryRef {
    /// The reference for a request whose conversation is `chat`'s messages, sent as `history`
    /// with `spans` summarised (S5).
    pub fn of(chat: &Chat, history: &[HistoryMessage], spans: &[SummarySpan]) -> Self {
        let messages = chat.messages();
        Self {
            count: messages.len(),
            fingerprint: fingerprint_with(messages, history, spans),
            tail_start: messages
                .iter()
                .rposition(|m| m.role() == "assistant")
                .map_or(0, |i| i + 1),
        }
    }
}

/// Each stored message and what was sent for it. `history` is the expanded copy sent to the
/// model (same order and length as the chat's messages). When the copy differs from the
/// stored text (files in front of it, or a `/name` replaced), only its first [`HEAD_CHARS`]
/// characters are kept.
pub fn describe_messages(
    chat: &Chat,
    history: &[HistoryMessage],
    uploads: &UploadStore,
    vision: bool,
) -> Vec<Value> {
    chat.messages()
        .iter()
        .zip(history)
        .map(|(m, h)| {
            let mut o = Map::new();
            o.insert("id".into(), Value::from(m.id()));
            o.insert("role".into(), Value::from(m.role()));
            if m.role() != "user" && m.role() != "assistant" {
                o.insert("skipped".into(), Value::from("not a chat message"));
                return Value::Object(o);
            }
            if is_withheld(h) {
                o.insert(
                    "skipped".into(),
                    Value::from(if h.role == crate::chat::service::switch::WITHHELD_QUICK {
                        "it came before a quick ask, and each quick ask starts fresh"
                    } else {
                        "it was for another computer, and you chose to start fresh on this one"
                    }),
                );
                return Value::Object(o);
            }
            if is_skipped(m, h) {
                o.insert(
                    "skipped".into(),
                    Value::from("an empty reply (stopped before any text) is not sent"),
                );
                return Value::Object(o);
            }
            o.insert("chars".into(), Value::from(js_len(&h.content)));
            if h.content == m.content() {
                o.insert("same".into(), Value::Bool(true));
            } else {
                // Files in front, or a /name replaced: how the model's copy starts.
                o.insert("ownChars".into(), Value::from(js_len(m.content())));
                o.insert(
                    "sentHead".into(),
                    Value::from(js_slice(&h.content, HEAD_CHARS)),
                );
            }
            if m.role() == "assistant"
                && m.get("thinking")
                    .and_then(JsonValue::as_str)
                    .is_some_and(|t| !t.is_empty())
            {
                o.insert(
                    "note".into(),
                    Value::from("its reasoning is not sent again"),
                );
            }
            if m.role() == "assistant" && m.get("fromWorkflow").is_some() {
                o.insert(
                    "note".into(),
                    Value::from(
                        "a workflow put it here, so it goes marked as data, not as a reply",
                    ),
                );
            }
            if m.role() == "user" && !m.attachments().is_empty() {
                let files: Vec<Value> = m
                    .attachments()
                    .iter()
                    .map(|a| describe_attachment(a, uploads, vision))
                    .collect();
                o.insert("attachments".into(), Value::Array(files));
            }
            if !h.images.is_empty() {
                o.insert("images".into(), Value::from(h.images.len()));
            }
            Value::Object(o)
        })
        .collect()
}

/// S5: marks the messages a summary was sent in place of. `summaries` are the record's
/// `summaries` entries (`id`, `firstIndex`, `lastIndex`); a covered entry keeps its id and
/// role and says which summary carried it.
pub fn mark_summarised(list: &mut [Value], summaries: &[Value]) {
    for s in summaries {
        let index = |k: &str| s.get(k).and_then(Value::as_u64).map(|n| n as usize);
        let (Some(first), Some(last)) = (index("firstIndex"), index("lastIndex")) else {
            continue;
        };
        let id = s.get("id").cloned().unwrap_or(Value::Null);
        for entry in list.iter_mut().take(last + 1).skip(first) {
            let Some(o) = entry.as_object_mut() else {
                continue;
            };
            let keep_id = o.get("id").cloned();
            let keep_role = o.get("role").cloned();
            o.clear();
            if let Some(v) = keep_id {
                o.insert("id".into(), v);
            }
            if let Some(v) = keep_role {
                o.insert("role".into(), v);
            }
            o.insert(
                "skipped".into(),
                Value::from(format!(
                    "not sent: the summary of messages {}–{} was sent instead",
                    first + 1,
                    last + 1
                )),
            );
            o.insert("summarised".into(), id.clone());
        }
    }
}

/// The record's `summaries` entries as spans for `build_chat_request` (S5).
pub fn spans_of(summaries: &[Value]) -> Vec<SummarySpan> {
    summaries
        .iter()
        .filter_map(|s| {
            Some(SummarySpan {
                compacted: s.get("compaction").is_some_and(Value::is_object),
                first: usize::try_from(s.get("firstIndex")?.as_u64()?).ok()?,
                last: usize::try_from(s.get("lastIndex")?.as_u64()?).ok()?,
                text: s.get("text")?.as_str()?.to_owned(),
            })
        })
        .collect()
}

fn describe_attachment(a: &JsonValue, uploads: &UploadStore, vision: bool) -> Value {
    let field = |k: &str| {
        a.as_object()
            .and_then(|o| o.get(k))
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let id = field("id");
    let name = field("name");
    let upload = (!id.is_empty())
        .then(|| uploads.get(&id).ok().flatten())
        .flatten();
    let Some(upload) = upload else {
        return json!({ "id": id, "name": name, "sent": "a note that the file is no longer on this PC" });
    };
    if upload.kind() == "image" {
        return json!({
            "id": id,
            "name": upload.name(),
            "kind": "image",
            "sent": if vision { "the image itself" } else { "a note that this model can't see images" },
        });
    }
    json!({
        "id": id,
        "name": upload.name(),
        "kind": upload.kind(),
        "chars": js_len(upload.text()),
        "head": js_slice(upload.text(), HEAD_CHARS),
        "truncated": upload.truncated(),
    })
}

/// A record's `api` for a compatible server; a record without one went to Ollama.
pub const OPENAI_API: &str = "openai";

/// Everything about one reply's request, filled in as the reply runs.
#[derive(Clone, Debug, Default)]
pub struct RequestRecord {
    pub compaction: Option<Value>,
    pub started_at: String,
    pub model: String,
    pub destination: Option<String>,
    /// H7: the connection's `address_id` (another computer only), so a later connection at
    /// the same address counts as another machine.
    pub destination_address: Option<String>,
    /// Stage 7: sent to a compatible server, in the OpenAI chat API's form (`api: "openai"`).
    pub server: bool,
    /// Review (2026-12-17): the furthest any of this reply's requests got: refused before
    /// sending, tried without an answer, or answered (see [`observatory_ollama::Delivery`]).
    pub delivery: observatory_ollama::Delivery,
    pub think: Option<bool>,
    pub options: Map<String, Value>,
    pub mode: String,
    pub system_text: String,
    /// `(label, chars)` of each part of the system prompt, in order.
    pub system_parts: Vec<(String, usize)>,
    pub system_note: Option<String>,
    pub workspace_context: Option<Value>,
    /// S16: the collections searched, the passages chosen and the message that carried them.
    /// `None` when knowledge is off, so those records are unchanged.
    pub knowledge: Option<Value>,
    /// H7: the notes from memory that were sent and the message that carried them. `None` when
    /// memory is off, so those records are unchanged.
    pub memory: Option<Value>,
    /// Every message before the reply, described (`messages[i]` is the chat's i-th message).
    pub messages: Vec<Value>,
    /// The compact reference stored instead of `messages` (see the module docs). `None`
    /// stores the full list, as records did before S1a.
    pub history: Option<HistoryRef>,
    pub rounds: Vec<Round>,
    pub total_ms: u64,
    pub energy: Option<Value>,
    pub context_limit: Option<u64>,
    /// Whether the model could see images (decides how image attachments were sent).
    pub vision: bool,
    /// The skill named by `/name` (the model's copy of the last message had it replaced).
    pub slash: Option<String>,
    /// Every tool definition offered in any round, once each, as sent.
    pub tool_defs: Vec<Value>,
    /// The tool calls and results sent back, all rounds (round N sent the first
    /// `extraMessages` of them, with any retirements recorded in its rounds applied for replay).
    pub extra: Vec<Value>,
    /// S5: the pre-send estimate of the first request (tokens, parts, method, the effective
    /// context and the reply allowance).
    pub estimate: Option<Value>,
    /// S5: the summaries sent in place of older messages (see `context.rs`), with their text.
    pub summaries: Vec<Value>,
    /// S5: `{estimated, evaluated}` when the first request looked truncated.
    pub possible_truncation: Option<Value>,
    /// H1 (Developer mode): the model's tool profile, every correction sent, the repeats
    /// refused and why lookups stopped. `None` in chat mode, so those records are unchanged.
    pub tools: Option<Value>,
    /// H3: capped command output and the command details shown on the reply.
    pub commands: Vec<Value>,
    pub agent: Option<Value>,
    /// Review step 1: your choice for earlier messages written for another machine
    /// (`{choice, through, origin, withheld}`), when it applied to this request.
    pub history_choice: Option<Value>,
}

impl RequestRecord {
    fn full_value(&self) -> Value {
        let mut v = self.base_value();
        if let (Some(tools), Some(o)) = (&self.tools, v.as_object_mut()) {
            o.insert("tools".into(), tools.clone());
        }
        if let Some(agent) = &self.agent {
            v["agent"] = agent.clone();
        }
        if let Some(context) = &self.workspace_context {
            v["workspaceContext"] = context.clone();
        }
        if let Some(knowledge) = &self.knowledge {
            v["knowledge"] = knowledge.clone();
        }
        if let Some(memory) = &self.memory {
            v["memory"] = memory.clone();
        }
        if let Some(destination) = &self.destination {
            v["destination"] = json!(destination);
            if let Some(address) = &self.destination_address {
                v["destinationAddress"] = json!(address);
            }
            // `requestAttempted` for older readers; `delivery` says whether it arrived.
            v["requestAttempted"] = json!(self.delivery != observatory_ollama::Delivery::NotSent);
            v["delivery"] = json!(self.delivery.id());
        }
        if self.server {
            v["api"] = json!(OPENAI_API);
        }
        if let Some(choice) = &self.history_choice {
            v["historyChoice"] = choice.clone();
        }
        if let Some(compaction) = &self.compaction {
            v["compaction"] = compaction.clone();
        }
        if let Some(energy) = &self.energy {
            v["gpuEnergy"] = energy.clone();
        }
        if !self.commands.is_empty() {
            v["commands"] = json!(self.commands);
        }
        v
    }

    fn base_value(&self) -> Value {
        json!({
            "version": VERSION,
            "startedAt": self.started_at,
            "model": self.model,
            "mode": self.mode,
            "think": self.think,
            "options": self.options,
            "contextLimit": self.context_limit,
            "system": {
                "text": self.system_text,
                "chars": js_len(&self.system_text),
                "parts": self.system_parts.iter().map(|(label, chars)| json!({ "label": label, "chars": chars })).collect::<Vec<_>>(),
                "note": self.system_note,
            },
            "messages": self.messages,
            "rounds": self.rounds.iter().map(Round::to_value).collect::<Vec<_>>(),
            "totalMs": self.total_ms,
            // Enough to rebuild each request body exactly (see crate::chat::request_body).
            "vision": self.vision,
            "slash": self.slash,
            "toolDefs": self.tool_defs,
            "extra": self.extra,
            "estimate": self.estimate,
            "summaries": self.summaries,
            "possibleTruncation": self.possible_truncation,
        })
    }

    /// Notes each tool definition of a request, the first time its name is seen.
    pub fn note_tools(&mut self, request: &Value) {
        let Some(tools) = request.get("tools").and_then(Value::as_array) else {
            return;
        };
        for t in tools {
            let name = t.pointer("/function/name").and_then(Value::as_str);
            let known = self
                .tool_defs
                .iter()
                .any(|d| d.pointer("/function/name").and_then(Value::as_str) == name);
            if !known {
                self.tool_defs.push(t.clone());
            }
        }
    }

    /// The record with every earlier message listed, at most [`MAX_RECORD_BYTES`] long: the
    /// form records had before S1a. The app no longer writes it; tests use it for the trimming
    /// rules and as a fixture for old records.
    #[cfg(test)]
    pub fn to_value(&self) -> Value {
        bounded(self.full_value())
    }

    /// The record as kept in the chat file, at most [`MAX_RECORD_BYTES`] long. With a
    /// [`HistoryRef`] its size no longer grows with the chat: `messages` is replaced by
    /// `history: {count, fingerprint, listed}`, where `listed` holds only the messages new in
    /// this turn (each with its `index`).
    pub fn to_stored_value(&self) -> Value {
        bounded(self.to_unbounded_stored_value())
    }

    pub(super) fn to_unbounded_stored_value(&self) -> Value {
        let mut v = self.full_value();
        if let (Some(h), Some(o)) = (&self.history, v.as_object_mut()) {
            o.remove("messages");
            let listed: Vec<Value> = self
                .messages
                .iter()
                .enumerate()
                .skip(h.tail_start)
                .map(|(i, m)| {
                    let mut m = m.clone();
                    if let Some(entry) = m.as_object_mut() {
                        entry.insert("index".into(), Value::from(i));
                    }
                    m
                })
                .collect();
            o.insert(
                "history".into(),
                json!({ "count": h.count, "fingerprint": h.fingerprint, "listed": listed }),
            );
        }
        v
    }
}

fn size(v: &Value) -> usize {
    serde_json::to_string(v).map_or(usize::MAX, |s| s.len())
}

/// The listed messages of a record: `messages` (full form) or `history.listed` (stored form).
fn message_list(v: &mut Value) -> Option<&mut Vec<Value>> {
    if v.get("messages").is_some() {
        return v.get_mut("messages").and_then(Value::as_array_mut);
    }
    v.get_mut("history")
        .and_then(|h| h.get_mut("listed"))
        .and_then(Value::as_array_mut)
}

fn each_message(v: &mut Value, f: impl Fn(&mut Map<String, Value>)) {
    if let Some(list) = message_list(v) {
        for m in list.iter_mut().filter_map(Value::as_object_mut) {
            f(m);
        }
    }
}

/// How many entries to drop from the front of `list` so the rest serialises (as a JSON array)
/// to under `limit` bytes, dropping at least one and keeping at least one. One pass: each
/// entry is measured once (review 04 R10; it used to re-serialise after every removal).
fn oldest_to_drop(list: &[Value], limit: usize) -> usize {
    let n = list.len();
    if n <= 1 {
        return 0;
    }
    let lens: Vec<usize> = list.iter().map(size).collect();
    // `[` + entries + commas + `]`, for entries k..n.
    let mut rest = 2 + lens.iter().sum::<usize>() + (n - 1);
    let mut dropped = 0;
    while n - dropped > 1 {
        rest -= lens[dropped] + 1; // the entry and the comma after it
        dropped += 1;
        if rest < limit {
            break;
        }
    }
    dropped
}

/// Shortens a record until it fits: first the starts of attachments and tool results, then
/// the system prompt's text, then the oldest messages, then the tool calls' arguments.
pub fn bounded(mut v: Value) -> Value {
    if size(&v) <= MAX_RECORD_BYTES {
        return v;
    }
    let mut notes: Vec<&str> = Vec::new();
    // 1. Attachment and result starts.
    each_message(&mut v, |m| {
        if let Some(files) = m.get_mut("attachments").and_then(Value::as_array_mut) {
            for f in files.iter_mut().filter_map(Value::as_object_mut) {
                f.remove("head");
            }
        }
    });
    if let Some(rounds) = v.get_mut("rounds").and_then(Value::as_array_mut) {
        for r in rounds.iter_mut() {
            if let Some(results) = r.get_mut("results").and_then(Value::as_array_mut) {
                for x in results.iter_mut().filter_map(Value::as_object_mut) {
                    x.remove("head");
                }
            }
        }
    }
    notes.push("the starts of files and tool results were left out");
    // 1b. The tool results sent back (the reply's lookups and skills keep them).
    if size(&v) > MAX_RECORD_BYTES
        && v.get("extra")
            .and_then(Value::as_array)
            .is_some_and(|e| !e.is_empty())
    {
        v["extra"] = Value::Null;
        notes.push("the tool results sent back are not kept here");
    }
    // 2. The system prompt's text (its length and parts stay).
    if size(&v) > MAX_RECORD_BYTES
        && let Some(system) = v.get_mut("system").and_then(Value::as_object_mut)
    {
        let text = system
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let short = js_slice(text, 20_000);
        system.insert("text".into(), Value::from(short));
        system.insert("textTrimmed".into(), Value::Bool(true));
        notes.push("the system prompt is shown only in part");
    }
    // 3. The oldest messages (their count stays).
    if size(&v) > MAX_RECORD_BYTES
        && let Some(list) = message_list(&mut v)
    {
        let dropped = oldest_to_drop(list, MAX_RECORD_BYTES / 2);
        list.drain(..dropped);
        if dropped > 0 {
            v["messagesLeftOut"] = Value::from(dropped);
            notes.push("the oldest messages are not listed");
        }
    }
    // 4. Tool call arguments.
    if size(&v) > MAX_RECORD_BYTES
        && let Some(rounds) = v.get_mut("rounds").and_then(Value::as_array_mut)
    {
        for r in rounds.iter_mut() {
            if let Some(calls) = r.get_mut("toolCalls").and_then(Value::as_array_mut) {
                for c in calls.iter_mut().filter_map(Value::as_object_mut) {
                    c.insert("args".into(), Value::Null);
                }
            }
        }
        notes.push("tool call details were left out");
    }
    // Last resort: the summary only.
    if size(&v) > MAX_RECORD_BYTES {
        let keep = [
            "version",
            "startedAt",
            "model",
            "mode",
            "think",
            "options",
            "contextLimit",
            "totalMs",
            "vision",
            "slash",
            "estimate",
            "possibleTruncation",
            "destination",
            "destinationAddress",
            "api",
            "requestAttempted",
            "delivery",
            "historyChoice",
            "gpuEnergy",
            "commands",
            "agent",
            "knowledge",
            "memory",
        ];
        let mut small = Map::new();
        for k in keep {
            if let Some(x) = v.get(k) {
                small.insert(k.into(), x.clone());
            }
        }
        if small.contains_key("agent")
            && let Some(rounds) = v["rounds"].as_array()
        {
            let steps: Vec<_> = rounds
                .iter()
                .flat_map(|round| round["permissions"].as_array().into_iter().flatten())
                .map(|step| {
                    json!({
                        "tool": step["tool"], "lookupId": step["lookupId"],
                        "decision": step["decision"], "rule": step["rule"],
                    })
                })
                .collect();
            small.insert("agentSteps".into(), json!(steps));
        }
        // The context itself is dropped, not that files from the workspace were read.
        if v.pointer("/workspaceContext/message").is_some() {
            small.insert("workspaceContextSent".into(), Value::Bool(true));
        }
        // A record for this PC keeps how far it got per round only: the summary keeps the
        // furthest one, so it doesn't read like an older record that never said.
        if !small.contains_key("delivery")
            && let Some(rounds) = v["rounds"].as_array()
        {
            const ORDER: [&str; 3] = ["notSent", "unconfirmed", "answered"];
            let furthest = rounds
                .iter()
                .filter_map(|r| r["delivery"].as_str())
                .filter_map(|d| ORDER.iter().position(|o| *o == d))
                .max();
            if let Some(i) = furthest {
                small.insert("delivery".into(), Value::from(ORDER[i]));
            }
        }
        let mut compact = Value::Object(small);
        if size(&compact) > MAX_RECORD_BYTES
            && let Some(commands) = compact["commands"].as_array_mut()
        {
            for command in commands.iter_mut().filter_map(Value::as_object_mut) {
                command.remove("stdout");
                command.remove("stderr");
            }
        }
        let note = if compact.get("commands").is_some() {
            "This request was too big to keep in full; its summary and command records are kept."
        } else {
            "This request was too big to keep in full; only its summary is kept."
        };
        compact["trimmed"] = Value::from(note);
        return compact;
    }
    v["trimmed"] = Value::from(format!("Trimmed to fit: {}.", notes.join("; ")));
    v
}

#[cfg(test)]
#[path = "request_record_tests.rs"]
mod tests;
