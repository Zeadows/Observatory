//! Errors in plain words, with a kind the caller can act on.

use crate::http::Server;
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
    /// The client was given a non-loopback address.
    NotLoopback,
    /// The caller's policy refused to send the request.
    RequestRefused,
    /// The caller cancelled.
    Cancelled,
    /// The request does not fit the model's context (S5): Ollama refused it with HTTP 400
    /// because `truncate: false` was sent. `needed` and `available` are Ollama's token counts
    /// (`None` when its text did not carry them).
    ContextOverflow {
        needed: Option<u64>,
        available: Option<u64>,
    },
    /// The server wants an API key, which this version cannot store or send.
    NeedsKey,
    /// This kind of server cannot do what was asked (unloading a model, for example).
    NotSupported,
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

    pub(crate) fn timeout(server: &Server) -> Self {
        Self::new(
            ErrorKind::Timeout,
            format!("{} took too long to answer", server.name),
        )
    }

    pub(crate) fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "Cancelled")
    }

    /// Whether trying again later could succeed by itself (D16): nothing listening yet (Ollama
    /// starting), no answer before the first byte, or "busy" (HTTP 429 or 503). A 500 is not:
    /// it is also Ollama's answer to a model that cannot load, which a retry only repeats.
    pub fn retryable(&self) -> bool {
        matches!(
            self.kind,
            ErrorKind::NotRunning | ErrorKind::Timeout | ErrorKind::Http(429 | 503)
        )
    }

    /// The typed overflow error for Ollama's refusal text, if `message` is one:
    /// `request (2434 tokens) exceeds the available context size (2048 tokens), ...` (seen on
    /// 0.40.21, D14) or the older `... longer than the context length` wording.
    pub fn context_overflow(message: &str) -> Option<Self> {
        let lower = message.to_ascii_lowercase();
        if !(lower.contains("exceeds the available context size")
            || lower.contains("longer than the context length"))
        {
            return None;
        }
        let numbers = numbers_before(&lower, " tokens");
        let (needed, available) = (numbers.first().copied(), numbers.get(1).copied());
        Some(Self::new(
            ErrorKind::ContextOverflow { needed, available },
            overflow_text(needed, available),
        ))
    }
}

/// Every whole number that `suffix` follows directly, in order ("(2434 tokens)" gives 2434).
fn numbers_before(text: &str, suffix: &str) -> Vec<u64> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(suffix) {
        let head = &rest[..at];
        let digits: String = head
            .chars()
            .rev()
            .take_while(char::is_ascii_digit)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        if let Ok(n) = digits.parse() {
            out.push(n);
        }
        rest = &rest[at + suffix.len()..];
    }
    out
}

/// `8192` as `8,192`.
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "It needs about 9,000 tokens and the model has room for 4,096.", as far as it is known.
fn overflow_sizes(needed: Option<u64>, available: Option<u64>) -> String {
    match (needed, available) {
        (Some(n), Some(a)) => format!(
            " It needs about {} tokens and the model has room for {}.",
            grouped(n),
            grouped(a)
        ),
        (None, Some(a)) => format!(" The model has room for {} tokens.", grouped(a)),
        _ => String::new(),
    }
}

/// [`overflow_text`] for a compatible server, whose context is set when it starts.
pub fn server_overflow_text(needed: Option<u64>, available: Option<u64>) -> String {
    let sizes = overflow_sizes(needed, available);
    format!(
        "This chat no longer fits the model's memory.{sizes} Nothing was cut or lost: your server \
         refused the request instead. Summarise older messages, start a new chat with a summary, \
         or start the server with a larger context."
    )
}

/// The plain-English text of a context overflow. Nothing was cut: Ollama refused the request.
pub fn overflow_text(needed: Option<u64>, available: Option<u64>) -> String {
    let sizes = overflow_sizes(needed, available);
    format!(
        "This chat no longer fits the model's memory.{sizes} Nothing was cut or lost: Ollama \
         refused the request instead. Summarise older messages, start a new chat with a \
         summary, or give the model more context in Settings › Model."
    )
}

impl fmt::Display for OllamaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for OllamaError {}

pub type Result<T> = std::result::Result<T, OllamaError>;
