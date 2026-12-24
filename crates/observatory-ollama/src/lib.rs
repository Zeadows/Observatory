//! Client for a local or explicitly configured self-hosted Ollama server.
//!
//! - [`OllamaClient`]: model discovery (`/api/tags`, `/api/show`, `/api/ps`), unload, version.
//! - [`OllamaClient::pull_model`] (S8a): Ollama downloads a model (`/api/pull`), with streamed
//!   [`PullProgress`] and cancel. Only ever started by the owner's click.
//! - [`OllamaClient::stream_chat`]: one streaming `/api/chat` turn, reported as normalised
//!   [`ChatEvent`]s (turn started, text and reasoning deltas, tool calls, usage, error, turn
//!   finished exactly once), with cancellation, a first-byte timeout, a stall timeout and a
//!   retry policy for "busy" replies.
//! - [`build_chat_request`]: the request body, with generation options checked against
//!   [`OPTION_LIMITS`] (unknown or out-of-range values are dropped), `truncate: false` and any
//!   summaries in place of the messages they cover (S5).
//! - [`InferenceProvider`] (D21): the minimal provider boundary, with [`OllamaProvider`],
//!   [`CompatibleProvider`] (a server that speaks the OpenAI chat API, stage 7) and
//!   [`effective_context`] (S5).
//!
//! # Loopback by default
//! The client refuses any address that is not loopback, and never offers or describes cloud
//! models. It speaks plain HTTP/1.1 over `std::net` (see `http.rs`): no TLS, no proxies, no
//! redirects, no async runtime and no dependencies beyond `serde`/`serde_json`. The app can supply a
//! self-hosted transport after it validates and authorises the remote origin.
//!
//! Ported from the owner's LOCAL app (`server/ollama/*.js`), whose behaviour it keeps.

mod chat;
mod client;
mod compat;
mod error;
mod http;
mod models;
mod provider;
mod pull;

pub use chat::{
    ChatEvent, ChatRequestInput, Delivery, FinishReason, HistoryMessage, MAX_ATTEMPTS,
    MAX_REPLY_BYTES, MAX_TIMEOUT_RETRIES, MAX_TOOL_CALLS_PER_RESPONSE, OPTION_LIMITS, RetryPolicy,
    RetryRecord, StreamConfig, SummarySpan, TurnOutcome, TurnStats, build_chat_request,
    filter_options, overflow_detail,
};
pub use client::{DEFAULT_ADDR, OllamaClient, SelfHostedTransport};
pub use compat::{
    COMPATIBLE_DEFAULT_CONTEXT, CompatibleProvider, compatible_quiet_limit, wire as compatible_wire,
};
pub use error::{ErrorKind, OllamaError, Result, grouped, overflow_text, server_overflow_text};
pub use http::CancelToken;
pub use models::{
    LoadedModel, ModelDetails, ModelShape, ModelSummary, is_cloud_model, parse_parameters,
};
pub use provider::{
    ContextLimits, ContextSource, Health, InferenceProvider, Locality, OLLAMA_DEFAULT_CONTEXT,
    OllamaProvider, ProviderError, checked, effective_context,
};
pub use pull::{MAX_STATUS_CHARS, PullConfig, PullOutcome, PullProgress, PullTally};

#[cfg(test)]
mod compat_tests;
#[cfg(test)]
mod pull_tests;
#[cfg(test)]
mod tests;
