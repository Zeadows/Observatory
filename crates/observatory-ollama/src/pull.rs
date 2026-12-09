//! S8a: downloading a model through Ollama's own `/api/pull`, with streamed progress and
//! cancel. Observatory itself never downloads anything: it asks the local Ollama (loopback
//! only, like every other call here) to pull a model, and Ollama fetches it.
//!
//! Ollama answers with NDJSON lines such as
//! `{"status":"pulling manifest"}`,
//! `{"status":"pulling 6a0746a1ec1a","digest":"sha256:6a07…","total":2019377376,"completed":241970}`,
//! `{"status":"verifying sha256 digest"}`, `{"status":"writing manifest"}` and finally
//! `{"status":"success"}`; or `{"error":"pull model manifest: file does not exist"}`.
//!
//! Cancel closes the connection; Ollama then stops the download and keeps what it already has,
//! so a later pull of the same model resumes. Every read is bounded like the chat stream's: a
//! first-byte timeout, a stall timeout, a line-length limit and the cancel token.

use crate::chat::LineSplitter;
use crate::client::OllamaClient;
use crate::error::{ErrorKind, OllamaError, Result};
use crate::http::{CancelToken, Conn, MAX_BODY_BYTES, error_from_body};
use crate::models::is_cloud_model;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

/// The longest status text kept from Ollama (it is shown to the owner).
pub const MAX_STATUS_CHARS: usize = 120;

/// Time limits for one pull.
#[derive(Clone, Debug)]
pub struct PullConfig {
    /// Longest wait for Ollama's first answer ("pulling manifest").
    pub first_byte_timeout: Duration,
    /// Longest silence once it has started. Verifying a large download can take minutes
    /// without a line, so this is generous.
    pub stall_timeout: Duration,
    /// Longest single NDJSON line (Ollama's are about 150 bytes).
    pub max_line_bytes: usize,
}

impl Default for PullConfig {
    fn default() -> Self {
        Self {
            first_byte_timeout: Duration::from_secs(60),
            stall_timeout: Duration::from_secs(300),
            max_line_bytes: 64 * 1024,
        }
    }
}

/// One progress line, cleaned.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PullProgress {
    /// Ollama's own words, without control characters and at most [`MAX_STATUS_CHARS`].
    pub status: String,
    /// The layer being downloaded (`sha256:…`), when this line is about one.
    pub digest: Option<String>,
    /// That layer's size and how much of it is here, in bytes.
    pub total: Option<u64>,
    pub completed: Option<u64>,
}

impl PullProgress {
    fn read(line: &Value) -> Self {
        let text = |k: &str| line.get(k).and_then(Value::as_str);
        let status: String = text("status")
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_STATUS_CHARS)
            .collect();
        let digest = text("digest")
            .filter(|d| d.len() <= 80 && d.bytes().all(|b| b.is_ascii_alphanumeric() || b == b':'))
            .map(str::to_owned);
        Self {
            status,
            digest,
            total: line.get("total").and_then(Value::as_u64),
            completed: line.get("completed").and_then(Value::as_u64),
        }
    }
}

/// How a pull ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PullOutcome {
    /// Ollama said `success`: the model is installed.
    Completed,
    /// The caller cancelled; Ollama keeps the part already downloaded.
    Cancelled,
    /// Ollama refused or the connection failed, with the reason in plain words.
    Failed(OllamaError),
}

/// Adds up the layers of one pull, for one overall progress figure.
#[derive(Clone, Debug, Default)]
pub struct PullTally {
    layers: BTreeMap<String, (u64, u64)>,
}

impl PullTally {
    /// Takes one progress line into account.
    pub fn add(&mut self, p: &PullProgress) {
        if let (Some(digest), Some(total)) = (&p.digest, p.total) {
            let done = p.completed.unwrap_or(0).min(total);
            let entry = self.layers.entry(digest.clone()).or_insert((0, total));
            entry.1 = total;
            entry.0 = entry.0.max(done);
        }
    }

    /// `(completed, total)` bytes over every layer seen so far.
    pub fn bytes(&self) -> (u64, u64) {
        self.layers
            .values()
            .fold((0, 0), |(c, t), (lc, lt)| (c + lc, t + lt))
    }
}

impl OllamaClient {
    /// Asks Ollama to download `name` and reports each progress line to `on_progress`, on the
    /// calling thread. Refuses cloud models. Never retries by itself: a pull is only ever
    /// started by the owner's click.
    pub fn pull_model(
        &self,
        name: &str,
        cancel: &CancelToken,
        config: &PullConfig,
        mut on_progress: impl FnMut(&PullProgress),
    ) -> PullOutcome {
        if is_cloud_model(name, &Value::Null) {
            return PullOutcome::Failed(OllamaError::new(
                ErrorKind::Cloud,
                "Cloud models are not available in this app",
            ));
        }
        match self.run_pull(name, cancel, config, &mut on_progress) {
            Ok(()) => PullOutcome::Completed,
            Err(e) if e.kind == ErrorKind::Cancelled => PullOutcome::Cancelled,
            Err(_) if cancel.is_cancelled() => PullOutcome::Cancelled,
            Err(e) => PullOutcome::Failed(e),
        }
    }

    fn run_pull(
        &self,
        name: &str,
        cancel: &CancelToken,
        config: &PullConfig,
        on_progress: &mut impl FnMut(&PullProgress),
    ) -> Result<()> {
        let body = serde_json::to_vec(&json!({ "model": name, "stream": true }))
            .expect("JSON values always serialise");
        let mut conn = Conn::send(
            self.addr,
            "POST",
            "/api/pull",
            Some(&body),
            cancel,
            config.first_byte_timeout,
        )?;
        let head = conn.read_head()?;
        if !(200..300).contains(&head.status) {
            return Err(error_from_body(
                head.status,
                &conn.read_body(MAX_BODY_BYTES).unwrap_or_default(),
            ));
        }
        conn.set_idle_limit(config.stall_timeout);
        let mut splitter = LineSplitter::new(config.max_line_bytes);
        let done = std::cell::Cell::new(false);
        let mut handle = |line: Value| -> Result<()> {
            if done.get() {
                return Ok(());
            }
            if let Some(err) = line.get("error") {
                let message = err.as_str().map_or_else(|| err.to_string(), str::to_owned);
                let message: String = message
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(300)
                    .collect();
                return Err(OllamaError::new(
                    ErrorKind::Http(500),
                    format!("Ollama could not download {name}: {message}"),
                ));
            }
            let progress = PullProgress::read(&line);
            on_progress(&progress);
            if progress.status == "success" {
                done.set(true);
            }
            Ok(())
        };
        while let Some(piece) = conn.next_body_piece()? {
            splitter.push(&piece, &mut handle)?;
            if done.get() {
                return Ok(());
            }
        }
        splitter.finish(&mut handle)?;
        if done.get() {
            Ok(())
        } else {
            Err(OllamaError::protocol(
                "Ollama ended the download before finishing it. Try again; it carries on from where it stopped.",
            ))
        }
    }
}
