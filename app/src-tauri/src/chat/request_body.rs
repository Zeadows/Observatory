//! "Copy request (JSON)" for "What was sent" (principle 9): the exact body of each request
//! (`/api/chat`, or `/v1/chat/completions` for a compatible server) behind one reply, rebuilt from the chat file and its stored request record.
//!
//! **Stored** in the record (`request_record.rs`): the model, the system prompt, the options
//! and thinking switch, the tool definitions offered, and the tool calls and results sent back
//! between rounds. **Rebuilt** from the chat: the conversation before the reply, through the
//! same `expand_history` the reply used (attached text files and PDFs are read again from
//! `<data>/uploads`, which keeps them while the chat exists). The rebuilt conversation is
//! checked against the lengths the record kept for each message (records before S1a) or
//! against the record's fingerprint of the conversation (since S1a); anything that does not
//! match or was not kept is listed in `notes` and makes `exact` false. The answer also
//! carries the list of earlier messages for the view (`messages`), since a compact record no
//! longer lists them itself.
//!
//! **Images are never copied.** Each base64 image in the body is replaced by a placeholder
//! such as `"<image: photo.png, 123 KiB>"` before the text leaves Rust, so the page and the
//! clipboard never see image data.
//!
//! **Summaries (S5).** The record keeps each summary that was sent, with its text and the
//! messages it stood for, so the body is rebuilt exactly as sent even after the summary was
//! removed (undo); the covered messages are listed as "not sent".

use crate::chat::request_record::{
    describe_messages, fingerprint_with, mark_summarised, mark_withheld, spans_of,
};
use crate::chat::service::{en_gb, js_len};
use crate::dev::tools::js_slice;
use crate::skills::session::{Slash, strip_slash};
use crate::uploads::service::expand_history;
use observatory_chats::{Chat, JsonValue, UploadStore, base64};
use observatory_ollama::{ChatRequestInput, HistoryMessage, build_chat_request, compatible_wire};
use serde_json::{Map, Value, json};

pub const NO_RECORD: &str = "This reply was written before Observatory kept a record of what was sent, so its request can't be rebuilt.";
pub const SUMMARY_ONLY: &str =
    "Only a summary of this request was kept (it was too big), so its body can't be rebuilt.";

/// A placeholder for one image: its name and size, never its data.
pub fn image_placeholder(name: &str, base64_text: &str) -> String {
    let bytes = base64::decoded_len(base64_text) as u64;
    let kib = if bytes == 0 { 0 } else { bytes.div_ceil(1024) };
    format!("<image: {name}, {} KiB>", en_gb(kib))
}

/// The names of the images `expand_history` sends for one user message, in order.
fn image_names(m: &observatory_chats::Message, uploads: &UploadStore) -> Vec<String> {
    m.attachments()
        .iter()
        .filter_map(|a| {
            let id = a.as_object()?.get("id")?.as_str()?;
            let upload = uploads.get(id).ok().flatten()?;
            (upload.kind() == "image").then(|| upload.name().to_owned())
        })
        .collect()
}

/// Replaces every image in `body.messages[*].images` by a placeholder. `names[i]` are the
/// image names of the i-th message. Returns how many images were replaced.
fn hide_images(body: &mut Value, names: &[Vec<String>]) -> usize {
    let mut count = 0;
    let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return 0;
    };
    for (i, m) in messages.iter_mut().enumerate() {
        let Some(images) = m.get_mut("images").and_then(Value::as_array_mut) else {
            continue;
        };
        for (j, img) in images.iter_mut().enumerate() {
            let data = img.as_str().unwrap_or_default();
            let name = names
                .get(i)
                .and_then(|n| n.get(j))
                .cloned()
                .unwrap_or_else(|| format!("image {}", j + 1));
            *img = Value::from(image_placeholder(&name, data));
            count += 1;
        }
    }
    count
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// Rebuilds the request bodies of the reply `message_id` in `chat`.
pub fn rebuild(chat: &Chat, message_id: &str, uploads: &UploadStore) -> Result<Value, String> {
    let index = chat
        .messages()
        .iter()
        .position(|m| m.id() == message_id)
        .ok_or_else(|| "That reply is not in this chat".to_owned())?;
    let reply = &chat.messages()[index];
    let record = reply
        .get("request")
        .map(JsonValue::to_serde_json)
        .filter(Value::is_object)
        .ok_or_else(|| NO_RECORD.to_owned())?;
    let Some(rounds) = record.get("rounds").and_then(Value::as_array) else {
        return Err(SUMMARY_ONLY.to_owned());
    };
    let mut notes: Vec<String> = Vec::new();

    // The conversation before the reply, as the reply's own turn expanded it.
    let mut model_copy = chat.clone();
    model_copy.messages_mut().truncate(index);
    let before = model_copy.clone(); // as stored (a `/name` still in place)
    if let Some(name) = text(&record, "slash")
        && let Some(last) = model_copy
            .messages_mut()
            .iter_mut()
            .rev()
            .find(|m| m.role() == "user")
    {
        let slash = Slash {
            name: name.to_owned(),
            rest: String::new(),
        };
        let stripped = strip_slash(last.content(), &slash);
        last.set_content(&stripped);
    }
    let vision = record.get("vision").and_then(Value::as_bool);
    if vision.is_none() {
        notes.push(
            "Whether the model could see images was not recorded; images are shown as they go to a model that can."
                .to_owned(),
        );
    }
    let mut history: Vec<HistoryMessage> =
        expand_history(uploads, &model_copy, vision.unwrap_or(true));
    // Review step 1: messages left out for another computer stay left out here.
    mark_withheld(&mut history, &record);
    let names: Vec<Vec<String>> = model_copy
        .messages()
        .iter()
        .map(|m| image_names(m, uploads))
        .collect();
    // S5: the summaries this request sent in place of older messages.
    let summaries: Vec<Value> = record
        .get("summaries")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let spans = spans_of(&summaries);
    // Records since S1a keep a fingerprint instead of the list (request_record.rs): the list
    // is rebuilt here and checked against it. Older records keep their own list.
    let compact = record.get("history").is_some_and(Value::is_object);
    let messages = if compact {
        check_history(&record, &model_copy, &history, &spans, &mut notes);
        let mut list = listed_messages(&record, &before, &history, uploads, vision.unwrap_or(true));
        if let Some(list) = list.as_array_mut() {
            mark_summarised(list, &summaries);
        }
        list
    } else {
        check_messages(&record, &model_copy, &history, &mut notes);
        record
            .get("messages")
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()))
    };

    // The system prompt, options, thinking and tools: as stored.
    let system = record.get("system").cloned().unwrap_or(Value::Null);
    if system.get("textTrimmed").and_then(Value::as_bool) == Some(true) {
        notes.push(
            "The system prompt was too long to keep in full; only its start is included."
                .to_owned(),
        );
    }
    let system_text = text(&system, "text").unwrap_or_default().to_owned();
    let options: Map<String, Value> = record
        .get("options")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let think = record.get("think").and_then(Value::as_bool);
    let defs: Vec<Value> = record
        .get("toolDefs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let extra: Option<Vec<Value>> = record.get("extra").and_then(Value::as_array).cloned();
    let model = text(&record, "model").unwrap_or_default().to_owned();

    // Bodies in "messages" order: system, the conversation, then the round's extra messages.
    // `names` is shifted by one when a system message leads.
    let lead = usize::from(!system_text.trim().is_empty());
    let mut shifted: Vec<Vec<String>> = vec![Vec::new(); lead];
    // build_chat_request drops empty assistant turns and other roles, and sends one message
    // per summary in place of the ones it covers (S5); keep names aligned.
    for (i, (n, h)) in names.iter().zip(&history).enumerate() {
        if let Some(span) = spans.iter().find(|s| s.first <= i && i <= s.last) {
            if i == span.first {
                shifted.push(Vec::new());
            }
            continue;
        }
        match h.role.as_str() {
            "user" => shifted.push(n.clone()),
            "assistant" if !h.content.is_empty() => shifted.push(Vec::new()),
            _ => {}
        }
    }

    let mut images_hidden = 0;
    let mut out = Vec::new();
    let mut retirements = Vec::<super::context::Retirement>::new();
    for (i, round) in rounds.iter().enumerate() {
        let offered: Vec<&str> = round
            .get("toolsOffered")
            .and_then(Value::as_array)
            .map(|t| t.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let mut tools = Vec::new();
        for name in &offered {
            match defs
                .iter()
                .find(|d| d.pointer("/function/name").and_then(Value::as_str) == Some(name))
            {
                Some(d) => tools.push(d.clone()),
                None => notes.push(format!(
                    "Request {}: the definition of the {name} tool was not kept for this reply, so it is left out.",
                    i + 1
                )),
            }
        }
        let want = round
            .get("extraMessages")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        let extra_messages = match &extra {
            Some(e) if e.len() >= want => e[..want].to_vec(),
            _ => {
                if want > 0 {
                    notes.push(format!(
                        "Request {}: the {want} tool messages sent back were not kept here (the reply's lookups have them), so they are left out.",
                        i + 1
                    ));
                }
                Vec::new()
            }
        };
        // H1: a Developer-mode request keeps its own thinking switch in its round.
        let round_think = round.get("think").and_then(Value::as_bool);
        let extra_count = extra_messages.len();
        let mut body = build_chat_request(&ChatRequestInput {
            model: model.clone(),
            history: history.clone(),
            system_prompt: Some(system_text.clone()),
            think: round_think.or(think).unwrap_or(false),
            supports_thinking: think.is_some(),
            options: options.clone(),
            tools,
            extra_messages,
            summaries: spans.clone(),
        });
        retirements.extend(
            round["retired"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|entry| {
                    serde_json::from_value::<super::context::Retirement>(entry.clone()).ok()
                }),
        );
        for retirement in &retirements {
            retirement.apply(&mut body, extra_count);
        }
        if let Some(level) = round.get("think").and_then(Value::as_str) {
            body["think"] = json!(level);
        }
        // H5: the workspace context message, unless a read grant was revoked before this request.
        // S16: the passages from the knowledge collections come before it. H7: and the notes
        // from memory before those.
        insert_contexts(
            &mut body,
            extra_count,
            [
                record.pointer("/memory/message").and_then(Value::as_str),
                record.pointer("/knowledge/message").and_then(Value::as_str),
                record
                    .pointer("/workspaceContext/message")
                    .and_then(Value::as_str)
                    .filter(|_| round["workspaceContextRemoved"] != true),
            ],
        );
        images_hidden += hide_images(&mut body, &shifted);
        // Stage 7: the same last step the request itself took.
        if text(&record, "api") == Some(super::request_record::OPENAI_API) {
            body = compatible_wire(&body);
        }
        let json = serde_json::to_string_pretty(&body).unwrap_or_default();
        out.push(json!({ "round": i + 1, "chars": js_len(&json), "json": json }));
    }
    notes.dedup();
    let mut stored = vec![
        "the model, system prompt, options and thinking switch",
        "the tools offered in each request",
        "the tool calls and results sent back between requests",
    ];
    let mut rebuilt = vec!["the conversation, from this chat and its attached files"];
    if compact {
        stored.push(
            "a fingerprint of the conversation in the request, and the messages new in that turn",
        );
        rebuilt.push("the list of earlier messages, checked against that fingerprint");
    } else {
        stored.push("the list of messages");
    }
    Ok(json!({
        "messageId": message_id,
        "exact": notes.is_empty(),
        "notes": notes,
        "stored": stored,
        "rebuilt": rebuilt,
        "imagesHidden": images_hidden,
        "rounds": out,
        // For the view's Messages section (a compact record does not list them itself).
        "messages": messages,
        "messagesLeftOut": if compact { 0 } else { record.get("messagesLeftOut").and_then(Value::as_u64).unwrap_or(0) },
        "messagesFrom": if compact { "rebuilt" } else { "stored" },
        "summaries": summaries,
    }))
}

/// H5, S16 and H7: put the notes from memory, the knowledge passages and the workspace
/// context (`contexts`, in that order) right after the
/// conversation (so after the newest user message) and before this reply's `extra` tool
/// messages. Everything before them, the system message included, is the same from one user turn
/// to the next.
pub(crate) fn insert_contexts(body: &mut Value, extra: usize, contexts: [Option<&str>; 3]) {
    if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
        for message in contexts.into_iter().flatten() {
            let at = messages.len().saturating_sub(extra);
            messages.insert(at, json!({ "role": "user", "content": message }));
        }
    }
}

/// H5: take the workspace context message back out (a read grant was revoked mid-reply).
pub(crate) fn remove_workspace_context(body: &mut Value, message: &str) {
    if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
        messages.retain(|m| !(m["role"] == "user" && m["content"] == message));
    }
}

/// The earlier messages of a compact record, described as the reply's turn described them:
/// rebuilt from the chat, with the messages the record lists itself (`history.listed`, by
/// `index`) taken from the record.
fn listed_messages(
    record: &Value,
    before: &Chat,
    history: &[HistoryMessage],
    uploads: &UploadStore,
    vision: bool,
) -> Value {
    let mut list = describe_messages(before, history, uploads, vision);
    let listed = record
        .pointer("/history/listed")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for entry in listed {
        let Some(i) = entry.get("index").and_then(Value::as_u64) else {
            continue;
        };
        if let Some(slot) = usize::try_from(i).ok().and_then(|i| list.get_mut(i))
            && text(slot, "id") == text(entry, "id")
        {
            let mut kept = entry.clone();
            if let Some(o) = kept.as_object_mut() {
                o.remove("index");
            }
            *slot = kept;
        }
    }
    Value::Array(list)
}

/// Checks the rebuilt conversation against a compact record's count and fingerprint.
fn check_history(
    record: &Value,
    chat: &Chat,
    history: &[HistoryMessage],
    spans: &[observatory_ollama::SummarySpan],
    notes: &mut Vec<String>,
) {
    let count = record
        .pointer("/history/count")
        .and_then(Value::as_u64)
        .map(|n| n as usize);
    let Some(count) = count else {
        notes.push(
            "The record does not say how many messages the request held, so the conversation could not be checked."
                .to_owned(),
        );
        return;
    };
    if count != chat.messages().len() {
        notes.push(format!(
            "The chat had {count} messages before this reply was written, and has {} now.",
            chat.messages().len()
        ));
        return;
    }
    let kept = text(record.get("history").unwrap_or(&Value::Null), "fingerprint");
    if kept != Some(fingerprint_with(chat.messages(), history, spans).as_str()) {
        notes.push(
            "The conversation before this reply has changed since the reply was written (a message was changed, or an attached file changed or went), so the conversation shown may not be exactly what the request held."
                .to_owned(),
        );
    }
}

/// Compares the rebuilt conversation with the lengths the record kept for each message.
fn check_messages(
    record: &Value,
    chat: &Chat,
    history: &[HistoryMessage],
    notes: &mut Vec<String>,
) {
    let Some(kept) = record.get("messages").and_then(Value::as_array) else {
        notes.push(
            "The record lists no messages, so the conversation could not be checked.".to_owned(),
        );
        return;
    };
    let left_out = record
        .get("messagesLeftOut")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    if kept.len() + left_out != chat.messages().len() {
        notes.push(format!(
            "The chat had {} messages before this reply was written, and has {} now.",
            kept.len() + left_out,
            chat.messages().len()
        ));
        return;
    }
    let mut differ = 0;
    for (k, (m, h)) in kept
        .iter()
        .zip(chat.messages().iter().zip(history).skip(left_out))
    {
        if text(k, "id") != Some(m.id()) {
            differ += 1;
            continue;
        }
        if k.get("skipped").is_some() {
            continue;
        }
        let chars = k.get("chars").and_then(Value::as_u64).map(|n| n as usize);
        let head_ok = text(k, "sentHead").is_none_or(|head| js_slice(&h.content, 200) == head);
        if chars != Some(js_len(&h.content)) || !head_ok {
            differ += 1;
        }
    }
    if differ > 0 {
        notes.push(format!(
            "{differ} message(s) differ from what was recorded (an attached file may have changed or gone), so the conversation shown may not be exactly what the request held."
        ));
    }
    if left_out > 0 {
        notes.push(format!(
            "The record could not list the {left_out} oldest messages, so they were not checked."
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_name_the_image_and_its_size_never_its_data() {
        let data = base64::encode(&vec![7u8; 126_000]);
        let p = image_placeholder("photo.png", &data);
        assert_eq!(p, "<image: photo.png, 124 KiB>");
        assert!(!p.contains(&data[..16]));
        assert_eq!(image_placeholder("x", ""), "<image: x, 0 KiB>");
        let mut body = json!({"messages": [
            {"role": "system", "content": "s"},
            {"role": "user", "content": "look", "images": [data, base64::encode(b"abc")]},
        ]});
        let names = vec![vec![], vec!["photo.png".to_owned()]];
        assert_eq!(hide_images(&mut body, &names), 2);
        assert_eq!(
            body["messages"][1]["images"][0],
            "<image: photo.png, 124 KiB>"
        );
        assert_eq!(body["messages"][1]["images"][1], "<image: image 2, 1 KiB>");
    }
}
