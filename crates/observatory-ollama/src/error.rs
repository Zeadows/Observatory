//! Errors in plain words, with a kind the caller can act on.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// Nothing is listening on Ollama's address.
    NotRunning,
    /// Ollama did not answer (or stopped answering) in time.
    Timeout,
    /// Ollama answered with this HTTP status.
    Http(u16),
    /// The reply was not valid HTTP, JSON or NDJSON, or broke a size limit.
    Protocol,
    /// A cloud model was asked for; this app is local only.
    Cloud,
    /// The client was given an address that is not on this machine.
    NotLoopback,
    /// The caller cancelled.
    Cancelled,
    /// Any other I/O failure.
    Io,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OllamaError {
    pub kind: ErrorKind,
    pub message: String,
}

impl OllamaError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub(crate) fn protocol(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Protocol, message)
    }

    pub(crate) fn timeout() -> Self {
        Self::new(ErrorKind::Timeout, "Ollama took too long to answer")
    }

    pub(crate) fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "Cancelled")
    }

    /// Whether trying again later could succeed.
    pub fn retryable(&self) -> bool {
        matches!(
            self.kind,
            ErrorKind::NotRunning | ErrorKind::Timeout | ErrorKind::Http(429 | 500 | 503)
        )
    }
}

impl fmt::Display for OllamaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for OllamaError {}

pub type Result<T> = std::result::Result<T, OllamaError>;
