//! The minimal inference-provider boundary (owner decision D21, review stage S5).
//!
//! [`InferenceProvider`] is what the chat needs from a model server: health, the model list,
//! one model's details (capabilities and context limits), what is loaded, one streamed chat
//! turn with cancel, and unload. Errors are the typed [`ProviderError`] (its [`ErrorKind`]
//! says what went wrong: not running, timeout, context overflow, cloud refused, ...).
//!
//! Rules kept in code:
//! - **Ollama is the only implementation** ([`OllamaProvider`]); there are no speculative
//!   providers. A second one is added only when the owner schedules it.
//! - **Local only.** Every provider declares a [`Locality`]; [`checked`] refuses anything but
//!   [`Locality::Local`] at construction, so a cloud provider can never be put in service.
//! - **Separate concerns.** The trait knows nothing about tools, permissions, agent harnesses
//!   or storage. The request body is the provider's own wire form, built by
//!   [`InferenceProvider::build_request`] from the neutral [`ChatRequestInput`]; the app's
//!   permission check still reads that body (see the S5 contract notes).
//!
//! The effective context (S5): what the model will actually use, never the trained length.
//! See [`effective_context`].

use crate::chat::{ChatEvent, ChatRequestInput, StreamConfig, TurnOutcome, build_chat_request};
use crate::client::OllamaClient;
use crate::error::{ErrorKind, OllamaError, Result};
use crate::http::CancelToken;
use crate::models::{LoadedModel, ModelDetails, ModelSummary};
use serde::Serialize;
use serde_json::{Map, Value};

/// A provider's typed error: [`ErrorKind`] plus a plain-English message.
pub type ProviderError = OllamaError;

/// Where a provider runs. Only `Local` may be used (see [`checked`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Locality {
    /// Local to the device (loopback only).
    Local,
    SelfHosted,
    /// On someone else's server. Declared so it can be refused; nothing implements it.
    Cloud,
}

/// What a health check found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Health {
    pub provider: &'static str,
    /// The server's own version text, when it gives one.
    pub version: Option<String>,
}

/// Ollama's own context when neither the request nor the model sets `num_ctx` and nothing is
/// loaded to ask. D14 measured 4096 on Ollama 0.40.21 (`/api/ps` `context_length`); other
/// versions or an `OLLAMA_CONTEXT_LENGTH` setting can differ, so the source says "default".
pub const OLLAMA_DEFAULT_CONTEXT: u64 = 4096;

/// Where the effective context came from, most to least certain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextSource {
    /// `num_ctx` sent with every request (the owner's option or a model-card value).
    Option,
    /// `num_ctx` in the model's own parameters (`/api/show`).
    Model,
    /// `context_length` of the loaded model (`/api/ps`).
    Loaded,
    /// Ollama's documented default ([`OLLAMA_DEFAULT_CONTEXT`]); nothing better was known.
    Default,
}

/// The context a request will actually run in, and the model's trained limit for reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ContextLimits {
    pub effective: u64,
    pub source: ContextSource,
    /// The longest context the model was trained for (`/api/show` `model_info`). Shown as
    /// "the model supports up to", never used as the limit.
    pub trained: Option<u64>,
}

/// The effective context: `num_ctx` from the request's options, else the model's own
/// `num_ctx`, else the loaded copy's `context_length` (when `loaded` lists this model), else
/// Ollama's default. Never the trained length (D14: trained 131072, effective 4096).
pub fn effective_context(
    options: &Map<String, Value>,
    details: &ModelDetails,
    loaded: Option<&[LoadedModel]>,
) -> ContextLimits {
    let trained = details.max_context;
    let positive = |n: Option<u64>| n.filter(|n| *n > 0);
    let option = positive(
        options
            .get("num_ctx")
            .and_then(Value::as_f64)
            .filter(|n| n.fract() == 0.0 && *n >= 1.0)
            .map(|n| n as u64),
    );
    let (effective, source) = if let Some(n) = option {
        (n, ContextSource::Option)
    } else if let Some(n) = positive(details.configured_context) {
        (n, ContextSource::Model)
    } else if let Some(n) = loaded.and_then(|list| {
        positive(
            list.iter()
                .find(|m| m.name == details.name)
                .and_then(|m| m.context_length),
        )
    }) {
        (n, ContextSource::Loaded)
    } else {
        (OLLAMA_DEFAULT_CONTEXT, ContextSource::Default)
    };
    ContextLimits {
        effective,
        source,
        trained,
    }
}

/// The inference boundary the chat uses (D21). See the module docs for its rules.
pub trait InferenceProvider: Send + Sync {
    /// A short stable id, such as `"ollama"`.
    fn id(&self) -> &'static str;
    /// Where it runs. [`checked`] refuses cloud providers.
    fn locality(&self) -> Locality;
    /// Whether the server answers, and its version.
    fn health(&self) -> Result<Health>;
    /// Installed local models (cloud ones are never listed).
    fn list_models(&self) -> Result<Vec<ModelSummary>>;
    /// One model's capabilities (vision, tools, thinking) and context limits.
    fn model_details(&self, name: &str) -> Result<ModelDetails>;
    /// Models loaded in memory now.
    fn loaded_models(&self) -> Result<Vec<LoadedModel>>;
    /// The context a request with `options` will run in for this model (see
    /// [`effective_context`]). Asks what is loaded only when nothing else sets it; a failure
    /// to ask falls back to the default, never to the trained length.
    fn context_limits(
        &self,
        details: &ModelDetails,
        options: &Map<String, Value>,
    ) -> ContextLimits {
        let first = effective_context(options, details, None);
        if first.source != ContextSource::Default {
            return first;
        }
        let loaded = self.loaded_models().ok();
        effective_context(options, details, loaded.as_deref())
    }
    /// The request body for one turn, in this provider's wire form.
    fn build_request(&self, input: &ChatRequestInput) -> Value;
    /// Streams one turn (see [`OllamaClient::stream_chat`]): `TurnStarted` first,
    /// `TurnFinished` exactly once last, visible retries, cancel through `cancel`.
    fn chat_stream(
        &self,
        request: &Value,
        cancel: &CancelToken,
        config: &StreamConfig,
        on_event: &mut dyn FnMut(ChatEvent),
    ) -> TurnOutcome;
    /// Frees a model's memory now.
    fn unload(&self, name: &str) -> Result<()>;
}

/// Refuses cloud providers. Self-hosted Ollama uses a transport authorised by the app.
pub fn checked<P: InferenceProvider + ?Sized>(provider: &P) -> Result<()> {
    match provider.locality() {
        Locality::Local | Locality::SelfHosted => Ok(()),
        Locality::Cloud => Err(OllamaError::new(
            ErrorKind::Cloud,
            format!(
                "Refusing the {} provider: Observatory only uses local models",
                provider.id()
            ),
        )),
    }
}

/// Ollama, through the [`OllamaClient`].
#[derive(Clone, Debug)]
pub struct OllamaProvider {
    client: OllamaClient,
}

impl OllamaProvider {
    /// Wraps a client (whose address is already loopback-checked) and checks the locality.
    pub fn new(client: OllamaClient) -> Result<Self> {
        let provider = Self { client };
        checked(&provider)?;
        Ok(provider)
    }

    pub fn client(&self) -> &OllamaClient {
        &self.client
    }
}

impl InferenceProvider for OllamaProvider {
    fn id(&self) -> &'static str {
        "ollama"
    }

    fn locality(&self) -> Locality {
        if self.client.is_self_hosted() {
            Locality::SelfHosted
        } else {
            Locality::Local
        }
    }

    fn health(&self) -> Result<Health> {
        Ok(Health {
            provider: self.id(),
            version: self.client.version()?,
        })
    }

    fn list_models(&self) -> Result<Vec<ModelSummary>> {
        self.client.list_models()
    }

    fn model_details(&self, name: &str) -> Result<ModelDetails> {
        self.client.model_details(name)
    }

    fn loaded_models(&self) -> Result<Vec<LoadedModel>> {
        self.client.loaded_models()
    }

    fn build_request(&self, input: &ChatRequestInput) -> Value {
        build_chat_request(input)
    }

    fn chat_stream(
        &self,
        request: &Value,
        cancel: &CancelToken,
        config: &StreamConfig,
        on_event: &mut dyn FnMut(ChatEvent),
    ) -> TurnOutcome {
        self.client.stream_chat(request, cancel, config, on_event)
    }

    fn unload(&self, name: &str) -> Result<()> {
        self.client.unload_model(name)
    }
}
