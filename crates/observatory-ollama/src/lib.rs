//! Loopback-only client for a local Ollama server.
//!
//! - [`OllamaClient`]: model discovery (`/api/tags`, `/api/show`, `/api/ps`), unload, version.
//! - [`OllamaClient::stream_chat`]: one streaming `/api/chat` turn, reported as normalised
//!   [`ChatEvent`]s (turn started, text and reasoning deltas, tool calls, usage, error, turn
//!   finished exactly once), with cancellation, a first-byte timeout, a stall timeout and a
//!   retry policy for "busy" replies.
//! - [`build_chat_request`]: the request body, with generation options checked against
//!   [`OPTION_LIMITS`] (unknown or out-of-range values are dropped).
//!
//! # Local only
//! The client refuses any address that is not loopback, and never offers or describes cloud
//! models. It speaks plain HTTP/1.1 over `std::net` (see `http.rs`): no TLS, no proxies, no
//! redirects, no async runtime and no dependencies beyond `serde`/`serde_json`.
//!
//! Ported from the owner's LOCAL app (`server/ollama/*.js`), whose behaviour it keeps.

mod chat;
mod client;
mod error;
mod http;
mod models;

pub use chat::{
    ChatEvent, ChatRequestInput, FinishReason, HistoryMessage, MAX_REPLY_BYTES, OPTION_LIMITS,
    RetryPolicy, StreamConfig, TurnOutcome, TurnStats, build_chat_request, filter_options,
};
pub use client::{DEFAULT_ADDR, OllamaClient};
pub use error::{ErrorKind, OllamaError, Result};
pub use http::CancelToken;
pub use models::{
    LoadedModel, ModelDetails, ModelShape, ModelSummary, is_cloud_model, parse_parameters,
};

#[cfg(test)]
mod tests;
