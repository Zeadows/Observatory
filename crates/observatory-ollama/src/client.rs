//! The client handle and its one-shot JSON calls.

use crate::error::{ErrorKind, OllamaError, Result};
use crate::http::{CancelToken, Conn, MAX_BODY_BYTES, error_from_body};
use serde_json::Value;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

/// Ollama's standard local address.
pub const DEFAULT_ADDR: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 11434);

/// A handle to one local Ollama server. Cheap to clone; holds no connection.
#[derive(Clone, Debug)]
pub struct OllamaClient {
    pub(crate) addr: SocketAddr,
    /// Overall timeout for one-shot calls (LOCAL used 15 s).
    pub(crate) timeout: Duration,
}

impl OllamaClient {
    /// A client for `addr`, which must be a loopback address (127.0.0.0/8 or ::1).
    pub fn new(addr: SocketAddr) -> Result<Self> {
        if !addr.ip().is_loopback() {
            return Err(OllamaError::new(
                ErrorKind::NotLoopback,
                format!("Refusing {addr}: Observatory only connects to Ollama over loopback"),
            ));
        }
        Ok(Self {
            addr,
            timeout: Duration::from_secs(15),
        })
    }

    /// The client for Ollama's default address, 127.0.0.1:11434.
    pub fn default_local() -> Self {
        Self::new(DEFAULT_ADDR).expect("the default address is loopback")
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Changes the timeout of one-shot calls (model lists, details, unload).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        timeout: Duration,
    ) -> Result<Value> {
        // The whole call, connecting included, ends by this moment (not only each wait).
        let deadline = Instant::now() + timeout;
        let body = body.map(|b| serde_json::to_vec(b).expect("JSON values always serialise"));
        let mut conn = Conn::send(
            self.addr,
            method,
            path,
            body.as_deref(),
            &CancelToken::new(),
            timeout,
        )?;
        conn.set_deadline(deadline);
        let head = conn.read_head()?;
        let bytes = conn.read_body(MAX_BODY_BYTES)?;
        if !(200..300).contains(&head.status) {
            return Err(error_from_body(head.status, &bytes));
        }
        serde_json::from_slice(&bytes)
            .map_err(|_| OllamaError::protocol("Ollama's reply was not valid JSON"))
    }

    pub(crate) fn get_json(&self, path: &str, timeout: Duration) -> Result<Value> {
        self.call("GET", path, None, timeout)
    }

    pub(crate) fn post_json(&self, path: &str, body: &Value, timeout: Duration) -> Result<Value> {
        self.call("POST", path, Some(body), timeout)
    }
}
