//! A scripted fake Ollama on 127.0.0.1 (a random free port). Shared by the service tests and by
//! the app's end-to-end self-test (`OBSERVATORY_SELFTEST_CHAT`, see `diag/selftest.rs`), so it is
//! compiled into the binary. Never talks to the real Ollama.

use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

pub struct Request {
    /// The request line and headers as received (S8b: the update tests read what was sent).
    #[cfg_attr(not(test), allow(dead_code))]
    pub head: String,
    pub path: String,
    pub body: Value,
}

type Handler = Arc<dyn Fn(&Request, &mut TcpStream) + Send + Sync>;

/// Serves every connection on its own thread (a turn may hang while another request comes
/// in), recording each request.
pub struct FakeOllama {
    pub addr: SocketAddr,
    #[cfg_attr(not(test), allow(dead_code))]
    pub requests: Arc<Mutex<Vec<(String, Value)>>>,
}

impl FakeOllama {
    pub fn start(handler: impl Fn(&Request, &mut TcpStream) + Send + Sync + 'static) -> Self {
        Self::start_at("127.0.0.1:0", handler)
    }

    /// Listens on `bind` (a loopback address and port of the test's choosing).
    pub fn start_at(
        bind: &str,
        handler: impl Fn(&Request, &mut TcpStream) + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind(bind).unwrap();
        let addr = listener.local_addr().unwrap();
        let requests: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
        let handler: Handler = Arc::new(handler);
        let log = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let handler = Arc::clone(&handler);
                let log = Arc::clone(&log);
                std::thread::spawn(move || {
                    let request = read_request(&mut stream);
                    log.lock()
                        .unwrap()
                        .push((request.path.clone(), request.body.clone()));
                    handler(&request, &mut stream);
                    let _ = stream.flush();
                });
            }
        });
        Self { addr, requests }
    }

    /// Bodies of the `/api/chat` requests received so far.
    #[cfg(test)]
    pub fn chat_bodies(&self) -> Vec<Value> {
        self.bodies("/api/chat")
    }

    /// Bodies of the requests for `path` received so far.
    #[cfg(test)]
    pub fn bodies(&self, path: &str) -> Vec<Value> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, body)| body.clone())
            .collect()
    }
}

pub fn read_request(stream: &mut TcpStream) -> Request {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.read(&mut buf).unwrap();
        data.extend_from_slice(&buf[..n]);
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&data[..end]).into_owned();
            let len = head
                .to_ascii_lowercase()
                .lines()
                .find_map(|l| l.strip_prefix("content-length:").map(str::to_owned))
                .map_or(0, |v| v.trim().parse::<usize>().unwrap());
            while data.len() < end + 4 + len {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0, "request body cut short");
                data.extend_from_slice(&buf[..n]);
            }
            let path = head
                .lines()
                .next()
                .and_then(|l| l.split(' ').nth(1))
                .unwrap_or("")
                .to_owned();
            let body = serde_json::from_slice(&data[end + 4..end + 4 + len]).unwrap_or(Value::Null);
            return Request { head, path, body };
        }
        assert!(n > 0, "connection closed before the request was complete");
    }
}

pub fn json_reply(s: &mut TcpStream, status: u16, body: &Value) {
    let body = body.to_string();
    let _ = write!(
        s,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
}

/// The head of a streamed (chunked NDJSON) reply.
pub fn stream_head(s: &mut TcpStream) {
    s.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n",
    )
    .unwrap();
}

/// One streamed JSON line.
pub fn chunk_line(s: &mut TcpStream, v: Value) -> std::io::Result<()> {
    let mut data = v.to_string().into_bytes();
    data.push(b'\n');
    write!(s, "{:x}\r\n", data.len())?;
    s.write_all(&data)?;
    s.write_all(b"\r\n")?;
    s.flush()
}

pub fn end_chunks(s: &mut TcpStream) {
    let _ = s.write_all(b"0\r\n\r\n");
}

/// Ollama's last line of a finished reply, with timings and token counts.
pub fn done_line() -> Value {
    json!({
        "done": true, "done_reason": "stop",
        "prompt_eval_count": 12, "eval_count": 50,
        "total_duration": 3_000_000_000u64, "load_duration": 1_000_000_000u64,
        "prompt_eval_duration": 200_000_000u64, "eval_duration": 1_000_000_000u64,
    })
}

/// S5: roughly what a real model counts for a request body (characters ÷ 4 plus a few tokens
/// per message), so the app's truncation check sees believable numbers.
pub fn prompt_tokens_of(body: &Value) -> u64 {
    let messages = body["messages"].as_array().map_or(&[][..], Vec::as_slice);
    let chars: usize = messages
        .iter()
        .map(|m| {
            m["content"]
                .as_str()
                .map_or(0, |t| t.encode_utf16().count())
        })
        .sum::<usize>()
        + body.get("tools").map_or(0, |t| t.to_string().len());
    (chars as u64).div_ceil(4) + 4 * messages.len() as u64
}

/// [`done_line`] with `prompt_eval_count` worked out from the request body.
pub fn done_line_for(body: &Value) -> Value {
    let mut line = done_line();
    line["prompt_eval_count"] = json!(prompt_tokens_of(body));
    line
}

/// Stage 7: a compatible server's streamed reply: each event, then `[DONE]`.
#[cfg(test)]
pub fn sse_reply(s: &mut TcpStream, events: &[Value]) {
    let mut out = String::from(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    );
    for event in events {
        out.push_str(&format!("data: {event}\n\n"));
    }
    out.push_str("data: [DONE]\n\n");
    let _ = s.write_all(out.as_bytes());
}

/// S5: Ollama 0.40.21's refusal of a request that does not fit (`truncate: false`, D14).
pub fn overflow_reply(s: &mut TcpStream, needed: u64, available: u64) {
    json_reply(
        s,
        400,
        &json!({ "error": format!(
            "request ({needed} tokens) exceeds the available context size ({available} tokens), try increasing it"
        ) }),
    );
}

/// `/api/show` for a model that can think (when `thinking`) and has `num_ctx 8192` set.
#[cfg(test)]
pub fn show_reply(thinking: bool) -> Value {
    let mut capabilities = vec!["completion"];
    if thinking {
        capabilities.push("thinking");
    }
    show_reply_with(&capabilities)
}

/// `/api/show` for a model with these capabilities (`tools` lets it call tools).
pub fn show_reply_with(capabilities: &[&str]) -> Value {
    json!({
        "details": {"family": "qwen3", "parameter_size": "8B", "quantization_level": "Q4_K_M"},
        "model_info": {"general.architecture": "qwen3", "qwen3.context_length": 40960},
        "parameters": "num_ctx 8192\nstop \"<|im_end|>\"",
        "capabilities": capabilities,
    })
}

/// A streamed line in which the model calls one tool (Ollama sends the arguments as an object).
pub fn tool_call_line(name: &str, arguments: Value) -> Value {
    json!({"message": {"role": "assistant", "content": "", "tool_calls": [
        {"function": {"name": name, "arguments": arguments}}
    ]}})
}

/// Streams `lines` and Ollama's final line as one reply.
#[cfg(test)]
pub fn stream_lines(s: &mut TcpStream, lines: &[Value]) {
    stream_head(s);
    for line in lines {
        if chunk_line(s, line.clone()).is_err() {
            return;
        }
    }
    let _ = chunk_line(s, done_line());
    end_chunks(s);
}
