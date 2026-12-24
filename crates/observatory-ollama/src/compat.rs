//! Client for a server that speaks the OpenAI chat API, with llama-server's extras when it has
//! them (stage 7, `docs/architecture/2026-12-24-compatible-server-connection.md`).
//!
//! The chat builds one neutral body for every provider (the shape `/api/chat` takes). [`wire`]
//! turns it into this API's body as the last step, and nothing else here changes what is sent.
//! The HTTP reader, timeouts, retries, cancel and size limits are Ollama's (`http.rs`,
//! `chat.rs`); only the event stream is read here.
//!
//! Fields were checked against llama.cpp's own source; the design note lists each one. Nothing
//! is assumed of a server that does not report it: a missing count is `None`, never 0.

use crate::chat::{
    ChatEvent, ChatRequestInput, FinishReason, Lines, MAX_TOOL_CALLS_PER_RESPONSE, Protocol,
    ReplyBudget, StreamConfig, TurnOutcome, TurnStats, build_chat_request, token_count,
    too_many_tool_calls,
};
use crate::client::{DEFAULT_ADDR, Link, SelfHostedTransport};
use crate::error::{ErrorKind, OllamaError, Result, server_overflow_text};
use crate::http::{COMPATIBLE, CancelToken, Conn};
use crate::models::{LoadedModel, ModelDetails, ModelShape, ModelSummary, is_cloud_model};
use crate::provider::{ContextLimits, ContextSource, Health, InferenceProvider, Locality, checked};
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The context assumed when the server does not report one and the setting was not changed.
pub const COMPATIBLE_DEFAULT_CONTEXT: u64 = 4096;

const CALL_TIMEOUT: Duration = Duration::from_secs(15);
/// The longest wait for the token counts and `[DONE]` once the reply itself has finished.
const AFTER_FINISH: Duration = Duration::from_secs(5);
/// How many stall limits a server may stay quiet between accepting a request and its first text
/// (10 minutes as set). KoboldCpp sends nothing of a reply with tools until all of it is written,
/// so a shorter wait would fail every long one. Stop works throughout.
const QUIET_START: u32 = 10;
/// How long that is. A transport with a limit of its own must allow more.
pub fn compatible_quiet_limit(config: &StreamConfig) -> Duration {
    config
        .stall_timeout
        .saturating_mul(QUIET_START)
        .max(config.first_byte_timeout)
}
/// The most of a server's own error text that is shown.
const MAX_ERROR_CHARS: usize = 600;
/// The most models taken from one server's list, in the server's own order.
const MAX_MODELS: usize = 1_000;

/// One server that speaks the OpenAI chat API. Cheap to clone; holds no open response.
#[derive(Clone, Debug)]
pub struct CompatibleProvider {
    link: Link,
    /// The context used when the server does not say (the "Context length" setting).
    fallback_context: u64,
    /// Overall timeout for one-shot calls.
    timeout: Duration,
}

/// What `/props` says about one model: llama-server's, or another server's of that shape
/// (KoboldCpp's has the context, the template and images, and no `build_info`).
#[derive(Debug, Default)]
struct Props {
    /// Only llama-server has one, so it is what names it.
    build: Option<String>,
    context: Option<u64>,
    vision: Option<bool>,
    tools: Option<bool>,
    thinking: bool,
    levels: bool,
    quantization: Option<String>,
}

impl CompatibleProvider {
    /// A server on this PC. `addr` must be loopback.
    pub fn new(addr: SocketAddr, fallback_context: u64) -> Result<Self> {
        let provider = Self {
            link: Link::loopback(&COMPATIBLE, addr)?,
            fallback_context,
            timeout: CALL_TIMEOUT,
        };
        checked(&provider)?;
        Ok(provider)
    }

    /// A server reached over a transport the app has validated and authorised.
    pub fn with_self_hosted_transport(
        transport: impl SelfHostedTransport + 'static,
        fallback_context: u64,
    ) -> Self {
        Self {
            link: Link {
                server: &COMPATIBLE,
                addr: DEFAULT_ADDR, // never dialled: the transport carries every request
                transport: Some(Arc::new(transport)),
            },
            fallback_context,
            timeout: CALL_TIMEOUT,
        }
    }

    pub fn with_fallback_context(mut self, context: u64) -> Self {
        self.fallback_context = context;
        self
    }

    /// Changes the timeout of one-shot calls (never of a reply).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn get(&self, path: &str, cancel: &CancelToken) -> Result<Value> {
        let (status, body) = self
            .link
            .exchange("GET", path, None, self.timeout, cancel)?;
        if !(200..300).contains(&status) {
            return Err(refusal(status, &body));
        }
        serde_json::from_slice(&body)
            .map_err(|_| OllamaError::protocol("Your server sent a reply that is not JSON"))
    }

    /// `/v1/models`, as it is.
    fn model_entries(&self, cancel: &CancelToken) -> Result<Vec<Value>> {
        let not_this_api = || {
            OllamaError::protocol(
                "Something answers at this address, but it does not offer the OpenAI chat API \
                 (it has no model list at /v1/models).",
            )
        };
        let mut list = self.get("/v1/models", cancel).map_err(|e| match e.kind {
            ErrorKind::Http(404 | 405) => not_this_api(),
            _ => e,
        })?;
        match list.get_mut("data").map(Value::take) {
            Some(Value::Array(models)) => Ok(models),
            _ => Err(not_this_api()),
        }
    }

    /// llama-server's `/props` for one model, or `None` when this is not llama-server or it
    /// does not say. `autoload=false`: asking must never make a router load a model.
    fn props(&self, name: &str, cancel: &CancelToken) -> Result<Option<Props>> {
        let path = format!("/props?model={}&autoload=false", query_value(name));
        match self.get(&path, cancel) {
            Ok(v) => Ok(Props::read(&v)),
            Err(e)
                if matches!(
                    e.kind,
                    ErrorKind::Cancelled
                        | ErrorKind::NeedsKey
                        | ErrorKind::NotRunning
                        | ErrorKind::RequestRefused
                        | ErrorKind::Timeout
                ) =>
            {
                Err(e)
            }
            Err(_) => Ok(None),
        }
    }
}

impl Props {
    fn read(v: &Value) -> Option<Self> {
        let build = v.get("build_info").and_then(Value::as_str);
        let context = v
            .pointer("/default_generation_settings/n_ctx")
            .and_then(context);
        let modalities = v.get("modalities").filter(|m| m.is_object());
        if build.is_none() && context.is_none() && modalities.is_none() {
            return None; // something else that happens to answer here
        }
        let template = v
            .get("chat_template")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let caps = v.get("chat_template_caps").unwrap_or(&Value::Null);
        let level = |name: &str| {
            caps.get("reasoning_effort_levels")
                .and_then(Value::as_array)
                .is_some_and(|l| l.iter().any(|x| x.as_str() == Some(name)))
        };
        // The levels the template tells apart. The app offers these three, so it needs them all.
        let levels = ["low", "medium", "high"].into_iter().all(level);
        Some(Self {
            build: build.map(str::to_owned),
            context,
            vision: modalities
                .and_then(|m| m.get("vision"))
                .and_then(Value::as_bool),
            tools: caps.get("supports_tools").and_then(Value::as_bool),
            // Some templates have no on/off switch, only levels.
            thinking: levels || template.contains("enable_thinking"),
            levels,
            quantization: v
                .get("model_ftype")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        })
    }
}

/// A size or parameter count: above zero, and small enough for the page to hold exactly.
fn positive(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| (1..=1 << 53).contains(n))
}

/// A context length the server reports.
fn context(v: &Value) -> Option<u64> {
    token_count(v).filter(|n| *n > 0)
}

/// The models this app can offer from `/v1/models`. One of Ollama's cloud names (`x:cloud`) is
/// left out: pointing this at Ollama's own `/v1` must not bring its cloud models in.
fn offered_name(entry: &Value) -> Option<String> {
    let name = entry.get("id")?.as_str().filter(|n| !n.trim().is_empty())?;
    // Only a name with a tag can be one of Ollama's; "my-cloud" is someone's own model.
    let tagged = if name.contains(':') { name } else { "" };
    (!is_cloud_model(tagged, entry)).then(|| name.to_owned())
}

/// 7,248,023,552 parameters as "7.2B".
fn parameter_size(n: u64) -> String {
    let n = n as f64;
    if n >= 1e9 {
        format!("{:.1}B", n / 1e9)
    } else {
        format!("{:.0}M", (n / 1e6).max(1.0))
    }
}

/// Percent-encodes everything but unreserved characters.
fn query_value(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn not_managed(what: &str) -> OllamaError {
    OllamaError::new(
        ErrorKind::NotSupported,
        format!("{what} Observatory doesn't manage it."),
    )
}

impl InferenceProvider for CompatibleProvider {
    fn id(&self) -> &'static str {
        "openai"
    }

    fn locality(&self) -> Locality {
        if self.link.transport.is_some() {
            Locality::SelfHosted
        } else {
            Locality::Local
        }
    }

    fn health(&self) -> Result<Health> {
        let cancel = CancelToken::new();
        self.model_entries(&cancel)?;
        let version = self
            .get("/props?autoload=false", &cancel)
            .ok()
            .and_then(|v| Props::read(&v))
            .and_then(|p| p.build)
            .map(|build| format!("llama-server {build}"));
        Ok(Health {
            provider: self.id(),
            version,
        })
    }

    fn list_models_cancellable(&self, cancel: &CancelToken) -> Result<Vec<ModelSummary>> {
        let mut models: Vec<ModelSummary> = self
            .model_entries(cancel)?
            .iter()
            .filter_map(|m| {
                Some(ModelSummary {
                    name: offered_name(m)?,
                    digest: None,
                    size: m.pointer("/meta/size").and_then(positive),
                    modified_at: None,
                    family: None,
                    parameter_size: m
                        .pointer("/meta/n_params")
                        .and_then(positive)
                        .map(parameter_size),
                    quantization: None,
                })
            })
            .take(MAX_MODELS)
            .collect();
        models.sort_by(|a, b| a.name.cmp(&b.name));
        models.dedup_by(|a, b| a.name == b.name);
        Ok(models)
    }

    fn model_details_cancellable(&self, name: &str, cancel: &CancelToken) -> Result<ModelDetails> {
        let entries = self.model_entries(cancel)?;
        let entry = entries
            .iter()
            .find(|m| offered_name(m).as_deref() == Some(name))
            .ok_or_else(|| {
                OllamaError::new(
                    ErrorKind::Http(404),
                    format!("Your server does not list the model '{name}'. Choose another model."),
                )
            })?;
        let props = self.props(name, cancel)?;
        let props = props.unwrap_or_default();
        let sees_images = entry
            .pointer("/architecture/input_modalities")
            .and_then(Value::as_array)
            .is_some_and(|kinds| kinds.iter().any(|k| k.as_str() == Some("image")));
        let vision = props.vision.unwrap_or(sees_images);
        // Without an answer the tools are offered, and the server decides.
        let tools = props.tools.unwrap_or(true);
        let capabilities = [
            ("completion", true),
            ("tools", tools),
            ("vision", vision),
            ("thinking", props.thinking),
            ("thinking_levels", props.levels),
        ]
        .into_iter()
        .filter(|(_, has)| *has)
        .map(|(c, _)| c.to_owned())
        .collect();
        Ok(ModelDetails {
            name: name.to_owned(),
            family: None,
            parameter_size: entry
                .pointer("/meta/n_params")
                .and_then(positive)
                .map(parameter_size),
            quantization: props.quantization,
            format: props.build.is_some().then(|| "gguf".to_owned()),
            max_context: entry.pointer("/meta/n_ctx_train").and_then(context),
            // What the server says it runs the model at; `context_limits` reads it.
            configured_context: props
                .context
                .or_else(|| entry.pointer("/meta/n_ctx").and_then(context))
                .or_else(|| {
                    // vLLM and TabbyAPI say `max_model_len`.
                    ["context_length", "max_model_len"]
                        .iter()
                        .find_map(|key| entry.get(key).and_then(context))
                }),
            parameters: Map::new(),
            capabilities,
            vision,
            tools,
            thinking: props.thinking,
            shape: ModelShape::default(),
        })
    }

    fn loaded_models_cancellable(&self, _: &CancelToken) -> Result<Vec<LoadedModel>> {
        Err(not_managed("Your server doesn't say what is loaded."))
    }

    /// The server's own context, else the setting. The setting's default is only a guess about
    /// the server, so it counts as one. `num_ctx` is Ollama's and never counts.
    fn context_limits_cancellable(
        &self,
        details: &ModelDetails,
        _: &Map<String, Value>,
        _: &CancelToken,
    ) -> ContextLimits {
        let (effective, source) = match details.configured_context {
            Some(n) => (n, ContextSource::Server),
            None if self.fallback_context == COMPATIBLE_DEFAULT_CONTEXT => {
                (COMPATIBLE_DEFAULT_CONTEXT, ContextSource::Default)
            }
            None => (self.fallback_context, ContextSource::Setting),
        };
        ContextLimits {
            effective,
            source,
            trained: details.max_context,
        }
    }

    fn build_request(&self, input: &ChatRequestInput) -> Value {
        build_chat_request(input)
    }

    fn wire<'a>(&self, neutral: &'a Value) -> Cow<'a, Value> {
        Cow::Owned(wire(neutral))
    }

    fn chat_stream_attempts(
        &self,
        cancel: &CancelToken,
        config: &StreamConfig,
        body_for_attempt: &mut dyn FnMut() -> Result<Vec<u8>>,
        on_event: &mut dyn FnMut(ChatEvent),
    ) -> TurnOutcome {
        Protocol {
            link: &self.link,
            path: "/v1/chat/completions",
            refusal,
            read: read_events,
        }
        .run(cancel, config, body_for_attempt, on_event)
    }

    fn unload(&self, _: &str) -> Result<()> {
        Err(not_managed(
            "A model on your server can't be unloaded from here.",
        ))
    }
}

/// The `/v1/chat/completions` body for a neutral body. Pure, so "What was sent" shows exactly
/// what went out. Anything this API has no place for (`num_ctx`, `truncate`) is left out.
pub fn wire(neutral: &Value) -> Value {
    let mut out = json!({
        "model": neutral.get("model").cloned().unwrap_or(Value::Null),
        "messages": wire_messages(neutral.get("messages").and_then(Value::as_array)),
        "stream": neutral.get("stream").cloned().unwrap_or(json!(true)),
    });
    if out["stream"] == json!(true) {
        out["stream_options"] = json!({ "include_usage": true });
    }
    if let Some(tools) = neutral.get("tools") {
        out["tools"] = tools.clone();
    }
    match neutral.get("format") {
        Some(Value::String(json)) if json == "json" => {
            out["response_format"] = json!({ "type": "json_object" });
        }
        Some(schema @ Value::Object(_)) => {
            out["response_format"] = json!({
                "type": "json_schema",
                "json_schema": { "name": "answer", "strict": true, "schema": schema },
            });
        }
        _ => {}
    }
    match neutral.get("think") {
        Some(Value::Bool(on)) => {
            out["chat_template_kwargs"] = json!({ "enable_thinking": on });
        }
        Some(Value::String(level)) => {
            out["chat_template_kwargs"] = json!({ "enable_thinking": true });
            out["reasoning_effort"] = json!(level);
        }
        _ => {}
    }
    for (key, value) in neutral
        .get("options")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        match key.as_str() {
            "num_ctx" => {}
            // -1 is "no limit", which here is saying nothing.
            "num_predict" => {
                if value.as_f64().is_some_and(|n| n >= 0.0) {
                    out["max_tokens"] = value.clone();
                }
            }
            _ => out[key.as_str()] = value.clone(),
        }
    }
    out
}

fn wire_messages(messages: Option<&Vec<Value>>) -> Vec<Value> {
    let mut next_id = 0;
    // Calls of the last assistant message that have no result yet: (id, tool name).
    let mut open: Vec<(String, String)> = Vec::new();
    messages
        .into_iter()
        .flatten()
        .map(|m| {
            let role = m.get("role").and_then(Value::as_str).unwrap_or("user");
            let content = m.get("content").and_then(Value::as_str).unwrap_or_default();
            if role == "tool" {
                let name = m.get("tool_name").and_then(Value::as_str);
                // Results come in the order of their calls; the name settles any doubt.
                let at = open
                    .iter()
                    .position(|(_, n)| Some(n.as_str()) == name)
                    .unwrap_or(0);
                let id = if at < open.len() {
                    open.remove(at).0
                } else {
                    next_id += 1;
                    format!("call_{next_id}")
                };
                return json!({ "role": "tool", "tool_call_id": id, "content": content });
            }
            let calls = m.get("tool_calls").and_then(Value::as_array);
            if let Some(calls) = calls.filter(|c| !c.is_empty()) {
                open.clear();
                let calls: Vec<Value> = calls
                    .iter()
                    .map(|call| {
                        let function = call.get("function").unwrap_or(call);
                        let name = function
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let arguments = match function.get("arguments") {
                            Some(Value::String(text)) => text.clone(),
                            Some(Value::Null) | None => "{}".to_owned(),
                            Some(other) => other.to_string(),
                        };
                        next_id += 1;
                        let id = format!("call_{next_id}");
                        open.push((id.clone(), name.to_owned()));
                        json!({ "id": id, "type": "function",
                                "function": { "name": name, "arguments": arguments } })
                    })
                    .collect();
                return json!({ "role": role, "content": content, "tool_calls": calls });
            }
            let images = m.get("images").and_then(Value::as_array);
            if let Some(images) = images.filter(|i| !i.is_empty()) {
                let mut parts = Vec::new();
                if !content.is_empty() {
                    parts.push(json!({ "type": "text", "text": content }));
                }
                parts.extend(images.iter().filter_map(Value::as_str).map(
                    |data| json!({ "type": "image_url", "image_url": { "url": image_url(data) } }),
                ));
                return json!({ "role": role, "content": parts });
            }
            json!({ "role": role, "content": content })
        })
        .collect()
}

/// A base64 image as a `data:` address. Its type is read from the first bytes. A placeholder
/// ("What was sent" hides image data) stays as it is.
fn image_url(data: &str) -> String {
    if data.starts_with('<') {
        return data.to_owned();
    }
    let kind = [("/9j/", "jpeg"), ("R0lGOD", "gif"), ("UklGR", "webp")]
        .into_iter()
        .find(|(start, _)| data.starts_with(start))
        .map_or("png", |(_, kind)| kind);
    format!("data:image/{kind};base64,{data}")
}

/// An answer with an error status, in plain words.
fn refusal(status: u16, body: &[u8]) -> OllamaError {
    let parsed = serde_json::from_slice::<Value>(body)
        .unwrap_or_else(|_| Value::String(plain_text(&String::from_utf8_lossy(body))));
    let error = parsed.get("error").unwrap_or(&parsed);
    error_from(status, error)
}

/// The words of an error that is not JSON: a line of text, or a proxy's HTML page.
fn plain_text(body: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    let html = body.trim_start().starts_with('<');
    for c in body.chars() {
        match c {
            '<' if html => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                text.push(' ');
            }
            _ if in_tag => {}
            c if c.is_control() => text.push(' '),
            c => text.push(c),
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What an error object says: `message`, or FastAPI's `detail`, which is text or a list of
/// `{ loc, msg }`. The list's `input` is what was sent, so it is left out.
fn error_words(error: &Value) -> String {
    if let Some(text) = error.as_str() {
        return text.to_owned();
    }
    for key in ["message", "detail"] {
        match error.get(key) {
            Some(Value::String(text)) if !text.trim().is_empty() => return text.clone(),
            Some(Value::Array(list)) => {
                let said: Vec<String> = list.iter().filter_map(detail_line).collect();
                return said.join("; ");
            }
            Some(inner @ Value::Object(_)) => return error_words(inner),
            _ => {}
        }
    }
    String::new()
}

fn detail_line(item: &Value) -> Option<String> {
    let said = item.as_str().or_else(|| item.get("msg")?.as_str())?;
    let place: Vec<String> = item
        .get("loc")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|part| {
            part.as_str()
                .map_or_else(|| part.to_string(), str::to_owned)
        })
        .collect();
    Some(if place.is_empty() {
        said.to_owned()
    } else {
        format!("{}: {said}", place.join("."))
    })
}

/// `error` is OpenAI's error object, or just its text.
fn error_from(status: u16, error: &Value) -> OllamaError {
    let field = |key: &str| error.get(key).and_then(Value::as_str).unwrap_or_default();
    let said: String = error_words(error)
        .trim()
        .chars()
        .take(MAX_ERROR_CHARS)
        .collect();
    let lower = said.to_ascii_lowercase();
    let about_a_key = field("type") == "authentication_error" || lower.contains("api key");
    if status == 401 || (status == 403 && about_a_key) {
        return OllamaError::new(
            ErrorKind::NeedsKey,
            "Your server needs a key, which is not supported yet. Start it without one to use \
             it here.",
        );
    }
    let count = |key: &str| error.get(key).and_then(context);
    let overflow = if field("type") == "exceed_context_size_error"
        || field("code") == "context_length_exceeded"
    {
        Some((count("n_prompt_tokens"), count("n_ctx")))
    } else {
        match OllamaError::context_overflow(&said).map(|e| e.kind) {
            Some(ErrorKind::ContextOverflow { needed, available }) => Some((needed, available)),
            _ => None,
        }
    };
    if let Some((needed, available)) = overflow {
        return OllamaError::new(
            ErrorKind::ContextOverflow { needed, available },
            server_overflow_text(needed, available),
        );
    }
    let message = if status == 503 && lower.contains("loading") {
        "Your server is still loading its model. Wait until it has finished, then try again."
            .to_owned()
    } else if said.is_empty() {
        format!("Your server replied {status}")
    } else {
        format!("Your server said: {said}")
    };
    OllamaError::new(ErrorKind::Http(status), message)
}

fn not_json() -> OllamaError {
    OllamaError::protocol("Your server sent a piece of the reply that is not JSON")
}

/// One tool call, arriving in pieces.
#[derive(Default)]
struct PartialCall {
    index: Option<u64>,
    id: String,
    name: String,
    arguments: String,
}

impl PartialCall {
    /// Arguments that are not JSON go on as text: the app's own check answers them.
    fn event(self) -> ChatEvent {
        let arguments = if self.arguments.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&self.arguments).unwrap_or(Value::String(self.arguments))
        };
        ChatEvent::ToolCall {
            name: self.name,
            arguments,
        }
    }
}

struct Reader<'a> {
    started: Instant,
    budget: ReplyBudget,
    calls: Vec<PartialCall>,
    usage: Value,
    timings: Value,
    /// The server's word for how the reply ended.
    finish: Option<String>,
    /// `[DONE]` has arrived.
    done: bool,
    streamed_text: bool,
    first_token_ms: Option<u64>,
    /// An event whose JSON goes on over more `data:` lines, up to the blank line that ends it.
    pending: Vec<u8>,
    max_event_bytes: usize,
    on_event: &'a mut dyn FnMut(ChatEvent),
}

impl Reader<'_> {
    fn line(&mut self, line: &[u8]) -> Result<()> {
        let line = line.trim_ascii();
        if line.is_empty() {
            return self.end_event();
        }
        // A server that failed, or ignored `stream`, may send bare JSON instead of events.
        let data = match line.strip_prefix(b"data:") {
            Some(data) => data.trim_ascii(),
            None if line.first() == Some(&b'{') => line,
            None => return Ok(()), // comments, `event:`, `id:`, `retry:`
        };
        if self.done || data.is_empty() {
            return Ok(());
        }
        if data == b"[DONE]" {
            self.end_event()?;
            self.done = true;
            return Ok(());
        }
        if self.pending.is_empty() {
            // Nearly every event is one line.
            match serde_json::from_slice(data) {
                Ok(chunk) => return self.chunk(&chunk),
                Err(_) if line.starts_with(b"data:") => {}
                Err(_) => return Err(not_json()),
            }
        }
        if self.pending.len() + data.len() >= self.max_event_bytes {
            return Err(not_json());
        }
        self.pending.extend_from_slice(data);
        self.pending.push(b'\n');
        Ok(())
    }

    /// Reads an event that came in several lines, once it is over.
    fn end_event(&mut self) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let event = std::mem::take(&mut self.pending);
        self.chunk(&serde_json::from_slice(&event).map_err(|_| not_json())?)
    }

    fn chunk(&mut self, chunk: &Value) -> Result<()> {
        if let Some(error) = chunk.get("error").filter(|e| !e.is_null()) {
            let status = error
                .get("code")
                .and_then(Value::as_u64)
                .and_then(|n| u16::try_from(n).ok())
                .unwrap_or(500);
            return Err(error_from(status, error));
        }
        for (key, slot) in [("usage", &mut self.usage), ("timings", &mut self.timings)] {
            if let Some(v) = chunk.get(key).filter(|v| v.is_object()) {
                *slot = v.clone();
            }
        }
        let Some(choice) = chunk.pointer("/choices/0") else {
            return Ok(());
        };
        if let Some(delta) = choice
            .get("delta")
            .or_else(|| choice.get("message"))
            .filter(|_| self.finish.is_none())
        {
            self.delta(delta)?;
        }
        // Some servers send "" until the end.
        if let Some(reason) = choice
            .get("finish_reason")
            .and_then(Value::as_str)
            .filter(|r| !r.is_empty())
        {
            self.finish.get_or_insert_with(|| reason.to_owned());
        }
        Ok(())
    }

    fn delta(&mut self, delta: &Value) -> Result<()> {
        let text_of = |key: &str| {
            delta
                .get(key)
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        };
        let reasoning = text_of("reasoning_content");
        let content = text_of("content");
        if reasoning.is_some() || content.is_some() {
            self.streamed_text = true;
            self.first_token_ms
                .get_or_insert(self.started.elapsed().as_millis() as u64);
        }
        if let Some(text) = reasoning {
            self.budget.take(text.len())?;
            (self.on_event)(ChatEvent::ReasoningDelta { text });
        }
        if let Some(text) = content {
            self.budget.take(text.len())?;
            (self.on_event)(ChatEvent::TextDelta { text });
        }
        for call in delta
            .get("tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            self.tool_call(call)?;
        }
        Ok(())
    }

    fn tool_call(&mut self, call: &Value) -> Result<()> {
        let index = call.get("index").and_then(Value::as_u64);
        let id = call.get("id").and_then(Value::as_str).unwrap_or_default();
        let named = call
            .pointer("/function/name")
            .or_else(|| call.get("name"))
            .and_then(Value::as_str)
            .is_some_and(|n| !n.is_empty());
        // `index` says which call a piece belongs to. Without one, a new id starts a new call.
        // Some servers number every whole call 0: another id with a name is another call.
        let at = match index {
            Some(_) => self
                .calls
                .iter()
                .rposition(|c| c.index == index)
                .filter(|at| {
                    let open = &self.calls[*at];
                    !(named && !open.name.is_empty() && !id.is_empty() && !open.id.is_empty())
                        || open.id == id
                }),
            None => self
                .calls
                .len()
                .checked_sub(1)
                .filter(|last| id.is_empty() || self.calls[*last].id == id),
        };
        let at = at.unwrap_or_else(|| {
            self.calls.push(PartialCall {
                index,
                id: id.to_owned(),
                ..PartialCall::default()
            });
            self.calls.len() - 1
        });
        if self.calls.len() > MAX_TOOL_CALLS_PER_RESPONSE {
            return Err(too_many_tool_calls());
        }
        let function = call.get("function").unwrap_or(call);
        if let Some(name) = function.get("name").and_then(Value::as_str) {
            self.budget.take(name.len())?;
            self.calls[at].name.push_str(name);
        }
        match function.get("arguments") {
            Some(Value::String(text)) => {
                self.budget.take(text.len())?;
                self.calls[at].arguments.push_str(text);
            }
            Some(whole @ Value::Object(_)) => {
                let text = whole.to_string();
                self.budget.take(text.len())?;
                self.calls[at].arguments = text;
            }
            _ => {}
        }
        Ok(())
    }

    /// The counts and timings the server gave. `prompt_tokens` includes the cached ones.
    fn stats(&self) -> TurnStats {
        let whole = |v: &Value, key: &str| v.get(key).and_then(token_count);
        let ms = |key: &str| {
            self.timings
                .get(key)
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite() && *n > 0.0)
        };
        let rounded = |n: Option<f64>| n.map(|n| n.round() as u64);
        // `cache_n` counts prompt tokens taken from the cache, `prompt_n` those evaluated.
        let cache_n = whole(&self.timings, "cache_n");
        let prompt_ms = ms("prompt_ms");
        let eval_ms = ms("predicted_ms");
        // A prompt is never empty, and text has tokens: a 0 there means "not counted".
        let wrote = self.streamed_text || !self.calls.is_empty();
        let output_tokens = whole(&self.usage, "completion_tokens")
            .filter(|n| *n > 0 || !wrote)
            .or_else(|| whole(&self.timings, "predicted_n"))
            .filter(|n| *n > 0 || !wrote);
        TurnStats {
            done_reason: self.finish.clone(),
            prompt_tokens: whole(&self.usage, "prompt_tokens")
                .filter(|n| *n > 0)
                .or_else(|| {
                    whole(&self.timings, "prompt_n")
                        .map(|n| n.saturating_add(cache_n.unwrap_or(0)))
                        .filter(|n| *n > 0)
                }),
            output_tokens,
            total_ms: rounded(prompt_ms.zip(eval_ms).map(|(p, e)| p + e)),
            load_ms: None,
            prompt_eval_ms: rounded(prompt_ms),
            eval_ms: rounded(eval_ms),
            time_to_first_token_ms: self.first_token_ms,
            decode_tokens_per_sec: output_tokens
                .filter(|n| *n > 0)
                .zip(eval_ms)
                .map(|(n, ms)| n as f64 / (ms / 1000.0)),
            cached_tokens: self
                .usage
                .pointer("/prompt_tokens_details/cached_tokens")
                .and_then(token_count)
                .or(cache_n),
        }
    }
}

/// Reads the server-sent events until `[DONE]`, or until the reply has finished and the server
/// says nothing more.
fn read_events(
    mut conn: Conn,
    config: &StreamConfig,
    started: Instant,
    stats: &mut TurnStats,
    on_event: &mut dyn FnMut(ChatEvent),
) -> Result<FinishReason> {
    let mut lines = Lines::new(config.max_line_bytes, &COMPATIBLE);
    let mut reader = Reader {
        started,
        budget: ReplyBudget::new(),
        calls: Vec::new(),
        usage: Value::Null,
        timings: Value::Null,
        finish: None,
        done: false,
        streamed_text: false,
        first_token_ms: None,
        pending: Vec::new(),
        max_event_bytes: config.max_line_bytes,
        on_event,
    };
    // The server has answered. It may now be quiet until its first text, or its whole reply.
    let quiet_start = compatible_quiet_limit(config);
    conn.set_idle_limit(quiet_start);
    let mut started_writing = false;
    let mut closing = false;
    let result = loop {
        match conn.next_body_piece() {
            Ok(Some(piece)) => {
                if let Err(e) = lines.push(&piece, |line| reader.line(line)) {
                    break Err(e);
                }
                if !started_writing && (reader.streamed_text || !reader.calls.is_empty()) {
                    conn.set_idle_limit(config.stall_timeout);
                    started_writing = true;
                }
                if reader.done {
                    break Ok(());
                }
                if reader.finish.is_some() && !closing {
                    // The reply is whole. Only the counts are still to come, so a server that
                    // never sends them must not hold the turn open.
                    closing = true;
                    conn.set_deadline(Instant::now() + AFTER_FINISH.min(config.stall_timeout));
                }
            }
            Ok(None) => break reader.line(&lines.rest()).and_then(|()| reader.end_event()),
            // Whatever goes wrong after the end of the reply takes nothing from it.
            Err(e) if reader.finish.is_some() && e.kind != ErrorKind::Cancelled => break Ok(()),
            Err(e) if e.kind == ErrorKind::Timeout && !started_writing => {
                break Err(OllamaError::new(
                    ErrorKind::Timeout,
                    format!(
                        "Your server accepted the request, then sent nothing for {} minutes. Some \
                         servers send a reply only once all of it is written. Try again, or ask \
                         for something shorter.",
                        quiet_start.as_secs().div_ceil(60)
                    ),
                ));
            }
            Err(e) => break Err(e),
        }
    };
    *stats = reader.stats();
    result?;
    if reader.finish.is_none() && !reader.done {
        return Err(OllamaError::protocol(
            "Your server ended the reply before finishing it",
        ));
    }
    if reader.finish.as_deref() == Some("error") {
        // What it wrote so far stays; a tool call that may be half written is not run.
        return Err(OllamaError::protocol(
            "Your server stopped this reply because of an error. Its own window or log may say why.",
        ));
    }
    for call in std::mem::take(&mut reader.calls) {
        if !call.name.is_empty() {
            (reader.on_event)(call.event());
        }
    }
    (reader.on_event)(ChatEvent::Usage {
        stats: stats.clone(),
    });
    Ok(match reader.finish.as_deref() {
        Some("length") => FinishReason::MaxTokens,
        _ => FinishReason::Completed,
    })
}
