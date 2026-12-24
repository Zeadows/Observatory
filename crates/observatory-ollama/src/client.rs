//! The client handle and its one-shot JSON calls.

use crate::chat::TurnStats;
use crate::error::{ErrorKind, OllamaError, Result};
use crate::http::{CancelToken, Conn, MAX_BODY_BYTES, OLLAMA, Server, error_from_body};
use serde_json::Value;
use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Ollama's standard local address.
pub const DEFAULT_ADDR: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 11434);

/// Transport for an explicitly configured server that is not reached over plain loopback HTTP.
/// The application owns address validation and consent. The reader emits an HTTP/1.1 status
/// line and headers, followed by the response body, and yields WouldBlock or TimedOut between
/// reads so the existing parser enforces reply deadlines and cancellation.
pub trait SelfHostedTransport: std::fmt::Debug + Send + Sync {
    /// `path` may carry a query (`/props?model=x`).
    fn send(&self, method: &str, path: &str, body: Option<&[u8]>) -> Result<Box<dyn Read + Send>>;
}

/// How requests reach one server, shared by both kinds of client.
#[derive(Clone, Debug)]
pub(crate) struct Link {
    pub server: &'static Server,
    pub addr: SocketAddr,
    pub transport: Option<Arc<dyn SelfHostedTransport>>,
}

impl Link {
    /// A direct link to `addr`, which must be a loopback address (127.0.0.0/8 or ::1).
    pub fn loopback(server: &'static Server, addr: SocketAddr) -> Result<Self> {
        if !addr.ip().is_loopback() {
            return Err(OllamaError::new(
                ErrorKind::NotLoopback,
                format!(
                    "Refusing {addr}: Observatory only connects to {} over loopback",
                    server.mid_sentence()
                ),
            ));
        }
        Ok(Self {
            server,
            addr,
            transport: None,
        })
    }

    pub fn connect(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        cancel: &CancelToken,
        timeout: Duration,
    ) -> Result<Conn> {
        if cancel.is_cancelled() {
            return Err(OllamaError::cancelled());
        }
        match &self.transport {
            Some(transport) => Ok(Conn::from_reader(
                self.server,
                transport.send(method, path, body)?,
                cancel,
                timeout,
            )),
            None => Conn::send(self.server, self.addr, method, path, body, cancel, timeout),
        }
    }

    /// One whole request: its status and body, all of it by `timeout` from now (connecting
    /// included, not only each wait).
    pub fn exchange(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<(u16, Vec<u8>)> {
        let deadline = Instant::now() + timeout;
        let body = body.map(|b| serde_json::to_vec(b).expect("JSON values always serialise"));
        let mut conn = self.connect(method, path, body.as_deref(), cancel, timeout)?;
        conn.set_deadline(deadline);
        let head = conn.read_head()?;
        Ok((head.status, conn.read_body(MAX_BODY_BYTES)?))
    }
}

/// A handle to one Ollama server. Cheap to clone; holds no open response.
#[derive(Clone, Debug)]
pub struct OllamaClient {
    pub(crate) link: Link,
    /// Overall timeout for one-shot calls (LOCAL used 15 s).
    pub(crate) timeout: Duration,
}

impl OllamaClient {
    /// A client for `addr`, which must be a loopback address (127.0.0.0/8 or ::1).
    pub fn new(addr: SocketAddr) -> Result<Self> {
        Ok(Self {
            link: Link::loopback(&OLLAMA, addr)?,
            timeout: Duration::from_secs(15),
        })
    }

    /// The client for Ollama's default address, 127.0.0.1:11434.
    pub fn default_local() -> Self {
        Self::new(DEFAULT_ADDR).expect("the default address is loopback")
    }

    pub fn addr(&self) -> SocketAddr {
        self.link.addr
    }

    pub fn with_self_hosted_transport(transport: impl SelfHostedTransport + 'static) -> Self {
        let mut client = Self::default_local();
        client.link.transport = Some(Arc::new(transport));
        client
    }

    pub fn is_self_hosted(&self) -> bool {
        self.link.transport.is_some()
    }

    pub(crate) fn connect(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        cancel: &CancelToken,
        timeout: Duration,
    ) -> Result<Conn> {
        self.link.connect(method, path, body, cancel, timeout)
    }

    /// Changes the timeout of one-shot calls (model lists, details, unload).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub(crate) fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<Value> {
        let (status, bytes) = self.link.exchange(method, path, body, timeout, cancel)?;
        if !(200..300).contains(&status) {
            return Err(error_from_body(status, &bytes));
        }
        // Ollama's delete endpoint may return HTTP 200 with no JSON body.
        if method == "DELETE" && bytes.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes)
            .map_err(|_| OllamaError::protocol("Ollama's reply was not valid JSON"))
    }

    pub(crate) fn get_json(&self, path: &str, timeout: Duration) -> Result<Value> {
        self.call("GET", path, None, timeout, &CancelToken::new())
    }

    pub(crate) fn post_json(&self, path: &str, body: &Value, timeout: Duration) -> Result<Value> {
        self.call("POST", path, Some(body), timeout, &CancelToken::new())
    }

    /// Embedded workspace text stays on the loopback Ollama server. `truncate: true` lets
    /// Ollama shorten one over-long input to the model's context instead of failing the
    /// whole batch. `keep_alive: 0` unloads the embedding model right away, leaving the
    /// VRAM to the chat model (at the cost of loading it again on the next turn).
    pub fn embed(
        &self,
        model: &str,
        input: &[String],
        cpu_only: bool,
        cancel: &CancelToken,
    ) -> Result<Vec<Vec<f32>>> {
        self.embed_keeping(model, input, cpu_only, 0, cancel)
    }

    /// [`Self::embed`] that keeps the model loaded for `keep_seconds` afterwards, so a run of
    /// batches (indexing a knowledge collection) does not load it again for each one.
    pub fn embed_keeping(
        &self,
        model: &str,
        input: &[String],
        cpu_only: bool,
        keep_seconds: u32,
        cancel: &CancelToken,
    ) -> Result<Vec<Vec<f32>>> {
        if self.is_self_hosted() {
            return Err(OllamaError::new(
                ErrorKind::NotLoopback,
                "Embeddings require local Ollama",
            ));
        }
        let mut body = serde_json::json!({"model": model, "input": input, "truncate": true, "keep_alive": keep_seconds});
        if cpu_only {
            body["options"] = serde_json::json!({"num_gpu": 0});
        }
        let reply = self.call("POST", "/api/embed", Some(&body), self.timeout, cancel)?;
        let vectors: Vec<Vec<f32>> = serde_json::from_value(reply["embeddings"].clone())
            .map_err(|_| OllamaError::protocol("Ollama did not return embedding vectors"))?;
        if vectors.len() != input.len()
            || vectors
                .iter()
                .any(|v| v.is_empty() || v.len() > 4096 || v.iter().any(|n| !n.is_finite()))
            || vectors
                .windows(2)
                .any(|pair| pair[0].len() != pair[1].len())
        {
            return Err(OllamaError::protocol(
                "Ollama returned inconsistent embedding vectors",
            ));
        }
        Ok(vectors)
    }

    /// One cancellable, bounded chat request, used by the local model test.
    pub fn chat_once(
        &self,
        mut body: Value,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<(Value, TurnStats)> {
        body["stream"] = Value::Bool(false);
        let reply = self.call("POST", "/api/chat", Some(&body), timeout, cancel)?;
        if reply["done"].as_bool() != Some(true) {
            return Err(OllamaError::protocol(
                "Ollama did not finish the test reply",
            ));
        }
        let stats = TurnStats::from_final(&reply);
        Ok((reply, stats))
    }
}
