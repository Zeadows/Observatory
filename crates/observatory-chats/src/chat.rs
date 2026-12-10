//! A chat and its messages, kept as ordered JSON so fields this crate does not know about
//! (from a newer LOCAL, say) survive a load, change and save, in their original places.
//!
//! File shape (LOCAL v1):
//! `{version: 1, id, title, titleSetByUser, model, createdAt, updatedAt, messages: [...]}`.
//! A user message is `{id, role: "user", content, createdAt, attachments?}`; an assistant
//! message is built by [`Message::assistant`].

use crate::ids::{new_message_id, now_iso};
use crate::json::{JsonObject, JsonValue};
use serde::Serialize;

const MESSAGES: &str = "messages";

/// One chat. Typed accessors cover LOCAL's fields; [`Chat::get`] and [`Chat::set`] reach the
/// rest. Text accessors return `""` when a field is missing or not text.
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    /// Every top-level field in file order. `messages` holds a `null` placeholder that marks
    /// its place; the real list lives in `messages`.
    fields: JsonObject,
    messages: Vec<Message>,
}

impl Chat {
    /// A new, empty chat exactly as LOCAL's `ChatStore.create` writes it.
    pub(crate) fn new(id: &str, model: &str, now: &str) -> Self {
        let mut fields = JsonObject::new();
        fields.insert("version", 1u64);
        fields.insert("id", id);
        fields.insert("title", "New chat");
        fields.insert("titleSetByUser", false);
        fields.insert("model", model);
        fields.insert("createdAt", now);
        fields.insert("updatedAt", now);
        fields.insert(MESSAGES, JsonValue::Null);
        Self {
            fields,
            messages: Vec::new(),
        }
    }

    /// Reads a chat from JSON text. The error says, in plain words, what is wrong.
    pub fn parse(text: &str) -> Result<Self, String> {
        let value = JsonValue::parse(text).map_err(|e| format!("not valid JSON ({e})"))?;
        Self::from_value(value)
    }

    /// Accepts any object whose `id` and `title` are text and whose `messages` is a list of
    /// objects: the parts LOCAL itself relies on when it lists and searches chats.
    pub fn from_value(value: JsonValue) -> Result<Self, String> {
        let JsonValue::Object(mut fields) = value else {
            return Err("it is not a JSON object".to_owned());
        };
        if fields.get("id").and_then(JsonValue::as_str).is_none() {
            return Err("it has no id".to_owned());
        }
        if fields.get("title").and_then(JsonValue::as_str).is_none() {
            return Err("it has no title".to_owned());
        }
        let Some(JsonValue::Array(list)) = fields.insert(MESSAGES, JsonValue::Null) else {
            return Err("it has no list of messages".to_owned());
        };
        let messages = list
            .into_iter()
            .map(|m| match m {
                JsonValue::Object(obj) => Ok(Message { fields: obj }),
                _ => Err("one of its messages is not a JSON object".to_owned()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { fields, messages })
    }

    /// The whole chat as one JSON object, in file order.
    pub fn to_value(&self) -> JsonValue {
        let mut fields = self.fields.clone();
        let list = self
            .messages
            .iter()
            .map(|m| JsonValue::Object(m.fields.clone()))
            .collect::<Vec<_>>();
        fields.insert(MESSAGES, list);
        JsonValue::Object(fields)
    }

    /// The exact file text LOCAL would write for this chat (`JSON.stringify(chat, null, 2)`).
    pub fn to_json_string(&self) -> String {
        crate::local_v1::encode_chat(self)
    }

    /// Why this chat must not be saved over here (it is from a newer Observatory), if so.
    pub fn read_only_reason(&self) -> Option<String> {
        match crate::local_v1::chat_version(self) {
            crate::local_v1::VersionCheck::Known => None,
            crate::local_v1::VersionCheck::ReadOnly(reason) => Some(reason),
        }
    }

    fn text(&self, key: &str) -> &str {
        self.fields
            .get(key)
            .and_then(JsonValue::as_str)
            .unwrap_or("")
    }

    pub fn id(&self) -> &str {
        self.text("id")
    }

    /// The format version; LOCAL writes `1`.
    pub fn version(&self) -> Option<u64> {
        self.fields.get("version").and_then(JsonValue::as_u64)
    }

    pub fn title(&self) -> &str {
        self.text("title")
    }

    /// Sets the title as is. [`crate::ChatStore::rename`] is the user-facing rename.
    pub fn set_title(&mut self, title: &str) {
        self.fields.insert("title", title);
    }

    pub fn title_set_by_user(&self) -> bool {
        self.fields
            .get("titleSetByUser")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false)
    }

    pub fn set_title_set_by_user(&mut self, value: bool) {
        self.fields.insert("titleSetByUser", value);
    }

    /// The model last used in this chat.
    pub fn model(&self) -> &str {
        self.text("model")
    }

    pub fn set_model(&mut self, model: &str) {
        self.fields.insert("model", model);
    }

    pub fn created_at(&self) -> &str {
        self.text("createdAt")
    }

    pub fn updated_at(&self) -> &str {
        self.text("updatedAt")
    }

    pub(crate) fn set_updated_at(&mut self, now: &str) {
        self.fields.insert("updatedAt", now);
    }

    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    pub fn messages_mut(&mut self) -> &mut Vec<Message> {
        &mut self.messages
    }

    /// Any top-level field except `messages` (use [`Chat::messages`]).
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        if key == MESSAGES {
            return None;
        }
        self.fields.get(key)
    }

    /// Sets any top-level field. `id` and `messages` are ignored here: the id names the file,
    /// and messages are changed through [`Chat::messages_mut`].
    pub fn set(&mut self, key: &str, value: impl Into<JsonValue>) {
        if key != MESSAGES && key != "id" {
            self.fields.insert(key, value);
        }
    }

    /// Removes a top-level field. `id` and `messages` cannot be removed.
    pub fn remove(&mut self, key: &str) -> Option<JsonValue> {
        if key == MESSAGES || key == "id" {
            return None;
        }
        self.fields.remove(key)
    }

    pub fn summary(&self) -> ChatSummary {
        ChatSummary {
            id: self.id().to_owned(),
            title: self.title().to_owned(),
            model: self.model().to_owned(),
            updated_at: self.updated_at().to_owned(),
            created_at: self.created_at().to_owned(),
            message_count: self.messages.len(),
            snippet: None,
            pinned: self.pinned(),
            read_only: self.read_only_reason().is_some(),
        }
    }

    /// Observatory's own `pinned: true` (LOCAL keeps keys it does not know, so a pinned chat
    /// stays readable there).
    pub fn pinned(&self) -> bool {
        self.fields.get("pinned") == Some(&JsonValue::Bool(true))
    }
}

/// One message. Text accessors return `""` when a field is missing or not text.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    fields: JsonObject,
}

impl Message {
    /// Wraps any JSON object as a message, keeping every field.
    pub fn from_object(fields: JsonObject) -> Self {
        Self { fields }
    }

    /// A new user message, as LOCAL's `userMessage` builds it: a fresh id, the text, the time
    /// now, and `attachments` only when there are some.
    pub fn user(content: &str, attachments: Vec<JsonValue>) -> Self {
        Self::user_at(&new_message_id(), content, &now_iso(), attachments)
    }

    pub(crate) fn user_at(
        id: &str,
        content: &str,
        created_at: &str,
        attachments: Vec<JsonValue>,
    ) -> Self {
        let mut fields = JsonObject::new();
        fields.insert("id", id);
        fields.insert("role", "user");
        fields.insert("content", content);
        fields.insert("createdAt", created_at);
        if !attachments.is_empty() {
            fields.insert("attachments", attachments);
        }
        Self { fields }
    }

    /// An assistant message with LOCAL's fields in LOCAL's order (`routes/chat-stream.js`).
    pub fn assistant(reply: AssistantReply) -> Self {
        let mut fields = JsonObject::new();
        fields.insert("id", reply.id);
        fields.insert("role", "assistant");
        fields.insert("content", reply.content);
        fields.insert("thinking", reply.thinking);
        fields.insert("model", reply.model);
        fields.insert("think", reply.think);
        fields.insert("createdAt", reply.created_at);
        fields.insert("stopped", reply.stopped);
        fields.insert("error", reply.error);
        // The context window the reply ran in rides along inside the stats, when there are any.
        // Observatory's own measurements follow LOCAL's keys (LOCAL ignores keys it does not know).
        let stats = reply.stats.map(|mut stats| {
            stats.insert("contextLimit", reply.context_limit);
            for (key, value) in reply.extra_stats.iter() {
                stats.insert(key, value.clone());
            }
            stats
        });
        fields.insert("stats", stats);
        if reply.developer {
            fields.insert("mode", "developer");
        }
        if !reply.lookups.is_empty() {
            fields.insert("lookups", reply.lookups);
        }
        if !reply.skills.is_empty() {
            fields.insert("skills", reply.skills);
        }
        if let Some(cost) = reply.skill_cost {
            fields.insert("skillCost", cost);
        }
        Self { fields }
    }

    fn text(&self, key: &str) -> &str {
        self.fields
            .get(key)
            .and_then(JsonValue::as_str)
            .unwrap_or("")
    }

    pub fn id(&self) -> &str {
        self.text("id")
    }

    /// `user` or `assistant`.
    pub fn role(&self) -> &str {
        self.text("role")
    }

    pub fn content(&self) -> &str {
        self.text("content")
    }

    pub fn set_content(&mut self, content: &str) {
        self.fields.insert("content", content);
    }

    pub fn created_at(&self) -> &str {
        self.text("createdAt")
    }

    /// The model's reasoning text (assistant messages).
    pub fn thinking(&self) -> &str {
        self.text("thinking")
    }

    pub fn set_thinking(&mut self, thinking: &str) {
        self.fields.insert("thinking", thinking);
    }

    /// The model that wrote this reply (assistant messages).
    pub fn model(&self) -> &str {
        self.text("model")
    }

    /// Whether the user stopped the reply part way.
    pub fn stopped(&self) -> bool {
        self.fields
            .get("stopped")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false)
    }

    /// Why the reply failed, if it did.
    pub fn error(&self) -> Option<&str> {
        self.fields.get("error").and_then(JsonValue::as_str)
    }

    /// Ollama's counts for the reply, plus `contextLimit`.
    pub fn stats(&self) -> Option<&JsonObject> {
        self.fields.get("stats").and_then(JsonValue::as_object)
    }

    /// The context window (tokens) the reply ran in, from `stats.contextLimit`.
    pub fn context_limit(&self) -> Option<u64> {
        self.stats()?.get("contextLimit")?.as_u64()
    }

    /// Files attached to a user message.
    pub fn attachments(&self) -> &[JsonValue] {
        self.list("attachments")
    }

    /// Developer-mode file lookups made while writing the reply.
    pub fn lookups(&self) -> &[JsonValue] {
        self.list("lookups")
    }

    /// Skills loaded or refused while writing the reply.
    pub fn skills(&self) -> &[JsonValue] {
        self.list("skills")
    }

    /// What each part of the skills prompt cost.
    pub fn skill_cost(&self) -> Option<&JsonValue> {
        self.fields.get("skillCost")
    }

    fn list(&self, key: &str) -> &[JsonValue] {
        self.fields
            .get(key)
            .and_then(JsonValue::as_array)
            .map_or(&[], Vec::as_slice)
    }

    /// Any field, known or not.
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        self.fields.get(key)
    }

    /// Sets any field; a new one is added after the existing ones.
    pub fn set(&mut self, key: &str, value: impl Into<JsonValue>) {
        self.fields.insert(key, value);
    }

    pub fn remove(&mut self, key: &str) -> Option<JsonValue> {
        self.fields.remove(key)
    }

    /// Every field in file order.
    pub fn fields(&self) -> &JsonObject {
        &self.fields
    }

    /// The message's fields, in file order (to store it elsewhere, e.g. as a version).
    pub fn into_fields(self) -> JsonObject {
        self.fields
    }
}

/// What a finished assistant reply records; see [`Message::assistant`].
#[derive(Clone, Debug, Default)]
pub struct AssistantReply {
    pub id: String,
    pub content: String,
    pub thinking: String,
    pub model: String,
    /// The thinking setting used, or `null` when the model cannot think.
    pub think: JsonValue,
    /// When the reply started.
    pub created_at: String,
    pub stopped: bool,
    pub error: Option<String>,
    /// Ollama's counts; `None` writes `"stats": null`.
    pub stats: Option<JsonObject>,
    /// Written as `stats.contextLimit` (`null` when unknown), only when there are stats.
    pub context_limit: Option<u64>,
    /// Extra measurements written into `stats` after `contextLimit`, only when there are stats.
    pub extra_stats: JsonObject,
    /// Writes `"mode": "developer"`.
    pub developer: bool,
    pub lookups: Vec<JsonValue>,
    pub skills: Vec<JsonValue>,
    pub skill_cost: Option<JsonValue>,
}

/// One row of the chat list, as LOCAL's `list()` and `search()` return it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSummary {
    pub id: String,
    pub title: String,
    pub model: String,
    pub updated_at: String,
    pub created_at: String,
    pub message_count: usize,
    /// For search results: the matching text with up to 40 characters either side.
    pub snippet: Option<String>,
    /// Observatory's own: the chat is pinned to the top of the list.
    pub pinned: bool,
    /// Observatory's own: the file is from a newer version and is never saved over here.
    pub read_only: bool,
}
