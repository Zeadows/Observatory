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

use crate::chat::service::js_len;
use crate::dev::tools::js_slice;
use observatory_chats::{Chat, JsonValue, UploadStore};
use observatory_ollama::{FinishReason, HistoryMessage, TurnStats};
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
}

impl Round {
    fn to_value(&self) -> Value {
        let s = self.stats.clone().unwrap_or_default();
        json!({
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
        })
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
            if m.role() == "assistant" && h.content.is_empty() {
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

/// Everything about one reply's request, filled in as the reply runs.
#[derive(Clone, Debug, Default)]
pub struct RequestRecord {
    pub started_at: String,
    pub model: String,
    pub think: Option<bool>,
    pub options: Map<String, Value>,
    pub mode: String,
    pub system_text: String,
    /// `(label, chars)` of each part of the system prompt, in order.
    pub system_parts: Vec<(String, usize)>,
    pub system_note: Option<String>,
    pub messages: Vec<Value>,
    pub rounds: Vec<Round>,
    pub total_ms: u64,
    pub context_limit: Option<u64>,
    /// Whether the model could see images (decides how image attachments were sent).
    pub vision: bool,
    /// The skill named by `/name` (the model's copy of the last message had it replaced).
    pub slash: Option<String>,
    /// Every tool definition offered in any round, once each, as sent.
    pub tool_defs: Vec<Value>,
    /// The tool calls and results sent back, all rounds (round N sent the first
    /// `extraMessages` of them).
    pub extra: Vec<Value>,
}

impl RequestRecord {
    fn full_value(&self) -> Value {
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

    /// The record as stored, at most [`MAX_RECORD_BYTES`] long.
    pub fn to_value(&self) -> Value {
        bounded(self.full_value())
    }
}

fn size(v: &Value) -> usize {
    serde_json::to_string(v).map_or(usize::MAX, |s| s.len())
}

fn each_message(v: &mut Value, f: impl Fn(&mut Map<String, Value>)) {
    if let Some(list) = v.get_mut("messages").and_then(Value::as_array_mut) {
        for m in list.iter_mut().filter_map(Value::as_object_mut) {
            f(m);
        }
    }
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
        && let Some(list) = v.get_mut("messages").and_then(Value::as_array_mut)
    {
        let mut dropped = 0;
        while list.len() > 1 {
            list.remove(0);
            dropped += 1;
            let probe = serde_json::to_string(&list).map_or(0, |s| s.len());
            if probe < MAX_RECORD_BYTES / 2 {
                break;
            }
        }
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
        ];
        let mut small = Map::new();
        for k in keep {
            if let Some(x) = v.get(k) {
                small.insert(k.into(), x.clone());
            }
        }
        small.insert(
            "trimmed".into(),
            Value::from("This request was too big to keep in full; only its summary is kept."),
        );
        return Value::Object(small);
    }
    v["trimmed"] = Value::from(format!("Trimmed to fit: {}.", notes.join("; ")));
    v
}

#[cfg(test)]
#[path = "request_record_tests.rs"]
mod tests;
