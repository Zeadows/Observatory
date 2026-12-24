//! The smallest HTTP/1.1 client that Ollama needs, over a blocking `TcpStream`.
//!
//! One request per connection (`Connection: close`). Bodies may be chunked, sized by
//! `Content-Length`, or end when the server closes. Every read is bounded:
//! - by an *idle limit*: the longest wait for the next byte (the caller changes it, for example
//!   from the first-byte timeout to the stall timeout once a stream has started);
//! - by a [`CancelToken`], checked every [`POLL`];
//! - by size limits, so a misbehaving server can never make us allocate without bound.
//!
//! Redirects are refused: a model server never sends them, so one means something else answered.
//!
//! Shared by both kinds of server; a [`Server`] says how each is named in messages.

use crate::error::{ErrorKind, OllamaError, Result};
use std::io::{ErrorKind as IoKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How often a blocked read wakes to check for cancellation.
pub(crate) const POLL: Duration = Duration::from_millis(100);
pub(crate) const MAX_HEADER_BYTES: usize = 64 * 1024;
pub(crate) const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// The kind of server a connection is to: how messages name it, and what it is asked for.
#[derive(Debug)]
pub(crate) struct Server {
    pub name: &'static str,
    /// What a user is told when nothing listens.
    pub not_running: &'static str,
    accept: &'static str,
}

pub(crate) static OLLAMA: Server = Server {
    name: "Ollama",
    not_running: "Ollama is not running",
    accept: "application/json, application/x-ndjson",
};

pub(crate) static COMPATIBLE: Server = Server {
    name: "Your server",
    not_running: "Your server is not answering. Start it, or check its address in Settings › Model.",
    accept: "application/json, text/event-stream",
};

/// Cooperative cancellation shared between the caller and a running request. Cheap to clone.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// The status line and the headers we use.
#[derive(Debug)]
pub(crate) struct Head {
    pub status: u16,
    chunked: bool,
    content_length: Option<usize>,
}

enum BodyState {
    Chunked { left_in_chunk: usize, done: bool },
    Length(usize),
    UntilClose { done: bool },
}

/// One open request/response.
pub(crate) struct Conn {
    server: &'static Server,
    stream: Box<dyn Read + Send>,
    buf: Vec<u8>,
    pos: usize,
    cancel: CancelToken,
    idle_limit: Duration,
    /// When set, no read waits past this moment, however steadily bytes trickle in
    /// (security review 2026-12-09: one-shot calls have a real overall timeout).
    deadline: Option<Instant>,
    body: Option<BodyState>,
}

impl Conn {
    /// Connects and sends one request. `body` is JSON text, if any.
    #[allow(clippy::too_many_arguments)] // one request, spelled out; `Link::connect` calls it
    pub fn send(
        server: &'static Server,
        addr: SocketAddr,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        cancel: &CancelToken,
        idle_limit: Duration,
    ) -> Result<Self> {
        if cancel.is_cancelled() {
            return Err(OllamaError::cancelled());
        }
        let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT.min(idle_limit)).map_err(
            |e| match e.kind() {
                IoKind::ConnectionRefused => {
                    OllamaError::new(ErrorKind::NotRunning, server.not_running)
                }
                IoKind::TimedOut | IoKind::WouldBlock => OllamaError::timeout(server),
                _ => OllamaError::new(
                    ErrorKind::Io,
                    format!("Could not reach {}: {e}", server.mid_sentence()),
                ),
            },
        )?;
        stream
            .set_read_timeout(Some(POLL))
            .and_then(|()| stream.set_write_timeout(Some(Duration::from_secs(10).min(idle_limit))))
            .and_then(|()| stream.set_nodelay(true))
            .map_err(|e| io_error(server, e))?;
        let mut head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: {}\r\nConnection: close\r\n",
            server.accept
        );
        if let Some(body) = body {
            head.push_str(&format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            ));
        }
        head.push_str("\r\n");
        let mut stream = stream;
        stream
            .write_all(head.as_bytes())
            .map_err(|e| io_error(server, e))?;
        if let Some(body) = body {
            stream.write_all(body).map_err(|e| io_error(server, e))?;
        }
        stream.flush().map_err(|e| io_error(server, e))?;
        Ok(Self::from_reader(
            server,
            Box::new(stream),
            cancel,
            idle_limit,
        ))
    }

    pub(crate) fn from_reader(
        server: &'static Server,
        stream: Box<dyn Read + Send>,
        cancel: &CancelToken,
        idle_limit: Duration,
    ) -> Self {
        Self {
            server,
            stream,
            buf: Vec::with_capacity(8192),
            pos: 0,
            cancel: cancel.clone(),
            idle_limit,
            deadline: None,
            body: None,
        }
    }

    /// Changes the longest wait for the next byte from now on.
    pub fn set_idle_limit(&mut self, limit: Duration) {
        self.idle_limit = limit;
    }

    /// Ends every read at `deadline`, even while bytes keep arriving.
    pub fn set_deadline(&mut self, deadline: Instant) {
        self.deadline = Some(deadline);
    }

    /// Reads more bytes into the buffer. Returns false at end of stream.
    fn fill(&mut self) -> Result<bool> {
        if self.pos > 0 && self.pos == self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        }
        let waited_since = Instant::now();
        let mut tmp = [0u8; 16 * 1024];
        loop {
            if self.cancel.is_cancelled() {
                return Err(OllamaError::cancelled());
            }
            if self.deadline.is_some_and(|d| Instant::now() >= d) {
                return Err(OllamaError::timeout(self.server));
            }
            match self.stream.read(&mut tmp) {
                Ok(0) => return Ok(false),
                Ok(n) => {
                    self.buf.extend_from_slice(&tmp[..n]);
                    return Ok(true);
                }
                Err(e) if matches!(e.kind(), IoKind::WouldBlock | IoKind::TimedOut) => {
                    if waited_since.elapsed() >= self.idle_limit {
                        return Err(OllamaError::timeout(self.server));
                    }
                }
                Err(e) if e.kind() == IoKind::Interrupted => {}
                Err(e) => return Err(io_error(self.server, e)),
            }
        }
    }

    /// Something this server did that ends the request, in plain words.
    fn bad(&self, what: &str) -> OllamaError {
        OllamaError::protocol(format!("{} {what}", self.server.name))
    }

    fn available(&self) -> &[u8] {
        &self.buf[self.pos..]
    }

    /// One CRLF-terminated line (without the CRLF), at most `max` bytes.
    fn read_line(&mut self, max: usize) -> Result<Vec<u8>> {
        loop {
            if let Some(i) = self.available().iter().position(|&b| b == b'\n') {
                let mut line = self.available()[..i].to_vec();
                self.pos += i + 1;
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(line);
            }
            if self.available().len() > max {
                return Err(self.bad("sent an over-long header line"));
            }
            if !self.fill()? {
                return Err(self.bad("closed the connection mid-reply"));
            }
        }
    }

    /// Reads the status line and headers.
    pub fn read_head(&mut self) -> Result<Head> {
        let mut total = 0;
        let status_line = self.read_line(MAX_HEADER_BYTES)?;
        total += status_line.len();
        let status_line = String::from_utf8_lossy(&status_line);
        let mut parts = status_line.splitn(3, ' ');
        let version = parts.next().unwrap_or_default();
        let status = parts.next().and_then(|s| s.parse::<u16>().ok());
        let Some(status) = status.filter(|_| version.starts_with("HTTP/1.")) else {
            return Err(OllamaError::protocol(format!(
                "Something other than {} answered (not HTTP)",
                self.server.mid_sentence()
            )));
        };
        let mut head = Head {
            status,
            chunked: false,
            content_length: None,
        };
        loop {
            let line = self.read_line(MAX_HEADER_BYTES)?;
            total += line.len() + 2;
            if total > MAX_HEADER_BYTES {
                return Err(self.bad("sent reply headers that were too large"));
            }
            if line.is_empty() {
                break;
            }
            let line = String::from_utf8_lossy(&line);
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
            if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
                head.chunked = true;
            } else if name == "content-length" {
                head.content_length = Some(
                    value
                        .parse()
                        .map_err(|_| self.bad("sent an invalid Content-Length"))?,
                );
            }
        }
        if (300..400).contains(&status) {
            return Err(OllamaError::new(
                ErrorKind::Protocol,
                format!(
                    "{} answered with a redirect; refusing to follow it",
                    self.server.name
                ),
            ));
        }
        self.body = Some(if head.chunked {
            BodyState::Chunked {
                left_in_chunk: 0,
                done: false,
            }
        } else if let Some(len) = head.content_length {
            BodyState::Length(len)
        } else {
            BodyState::UntilClose { done: false }
        });
        Ok(head)
    }

    /// The next piece of the body, or `None` at its end. Pieces have no particular size.
    pub fn next_body_piece(&mut self) -> Result<Option<Vec<u8>>> {
        loop {
            let state = self
                .body
                .as_mut()
                .expect("read_head before reading the body");
            match state {
                BodyState::Length(0) | BodyState::UntilClose { done: true } => return Ok(None),
                BodyState::Chunked { done: true, .. } => return Ok(None),
                BodyState::Length(_) => {
                    if self.pos == self.buf.len() && !self.fill()? {
                        return Err(self.bad("closed the connection mid-reply"));
                    }
                    let state = self.body.as_mut().expect("body state");
                    let BodyState::Length(left) = state else {
                        unreachable!()
                    };
                    let take = (*left).min(self.buf.len() - self.pos);
                    let piece = self.buf[self.pos..self.pos + take].to_vec();
                    self.pos += take;
                    *left -= take;
                    return Ok(Some(piece));
                }
                BodyState::UntilClose { .. } => {
                    if self.pos == self.buf.len() && !self.fill()? {
                        self.body = Some(BodyState::UntilClose { done: true });
                        return Ok(None);
                    }
                    let piece = self.buf[self.pos..].to_vec();
                    self.pos = self.buf.len();
                    return Ok(Some(piece));
                }
                BodyState::Chunked { left_in_chunk, .. } if *left_in_chunk > 0 => {
                    if self.pos == self.buf.len() && !self.fill()? {
                        return Err(self.bad("closed the connection mid-reply"));
                    }
                    let state = self.body.as_mut().expect("body state");
                    let BodyState::Chunked { left_in_chunk, .. } = state else {
                        unreachable!()
                    };
                    let take = (*left_in_chunk).min(self.buf.len() - self.pos);
                    let piece = self.buf[self.pos..self.pos + take].to_vec();
                    self.pos += take;
                    *left_in_chunk -= take;
                    if *left_in_chunk == 0 {
                        let end = self.read_line(16)?; // the CRLF after the chunk data
                        if !end.is_empty() {
                            return Err(self.bad("sent a malformed chunk"));
                        }
                    }
                    return Ok(Some(piece));
                }
                BodyState::Chunked { .. } => {
                    let line = self.read_line(1024)?;
                    let size_text = String::from_utf8_lossy(&line);
                    let size_text = size_text.split(';').next().unwrap_or_default().trim();
                    let size = usize::from_str_radix(size_text, 16)
                        .map_err(|_| self.bad("sent a malformed chunk size"))?;
                    if size == 0 {
                        // Trailers (normally none) end with an empty line.
                        while !self.read_line(MAX_HEADER_BYTES)?.is_empty() {}
                        self.body = Some(BodyState::Chunked {
                            left_in_chunk: 0,
                            done: true,
                        });
                        return Ok(None);
                    }
                    self.body = Some(BodyState::Chunked {
                        left_in_chunk: size,
                        done: false,
                    });
                }
            }
        }
    }

    /// The whole body, refusing anything over `max` bytes.
    pub fn read_body(&mut self, max: usize) -> Result<Vec<u8>> {
        let mut body = Vec::new();
        while let Some(piece) = self.next_body_piece()? {
            if body.len() + piece.len() > max {
                return Err(self.bad("sent a reply that was too large"));
            }
            body.extend_from_slice(&piece);
        }
        Ok(body)
    }
}

impl Server {
    /// The name inside a sentence ("Could not reach your server").
    pub fn mid_sentence(&self) -> &'static str {
        if std::ptr::eq(self, &COMPATIBLE) {
            "your server"
        } else {
            self.name
        }
    }
}

fn io_error(server: &Server, e: std::io::Error) -> OllamaError {
    match e.kind() {
        IoKind::ConnectionReset | IoKind::ConnectionAborted | IoKind::BrokenPipe => {
            OllamaError::new(
                ErrorKind::Io,
                format!("{} closed the connection", server.name),
            )
        }
        IoKind::TimedOut | IoKind::WouldBlock => OllamaError::timeout(server),
        _ => OllamaError::new(
            ErrorKind::Io,
            format!("Could not reach {}: {e}", server.mid_sentence()),
        ),
    }
}

/// The message Ollama gives in an error body (`{"error": "..."}`), or a plain fallback.
pub(crate) fn error_from_body(status: u16, body: &[u8]) -> OllamaError {
    let message = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_owned))
        .unwrap_or_else(|| format!("Ollama replied {status}"));
    // S5: `truncate: false` turns a too-long prompt into HTTP 400 with the token counts.
    if let Some(overflow) = OllamaError::context_overflow(&message) {
        return overflow;
    }
    OllamaError::new(ErrorKind::Http(status), message)
}
