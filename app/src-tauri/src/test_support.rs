//! Shared by the service tests: a scripted fake Ollama on 127.0.0.1 (a random free port) and a
//! temporary data folder. Never talks to the real Ollama.

use observatory_chats::now_iso;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

// ---- Fake Ollama -------------------------------------------------------------------------

pub struct Request {
    pub path: String,
    pub body: Value,
}

type Handler = Arc<dyn Fn(&Request, &mut TcpStream) + Send + Sync>;

/// Serves every connection on its own thread (a turn may hang while another request comes
/// in), recording each request.
pub struct FakeOllama {
    pub addr: SocketAddr,
    pub requests: Arc<Mutex<Vec<(String, Value)>>>,
}

impl FakeOllama {
    pub fn start(handler: impl Fn(&Request, &mut TcpStream) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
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
    pub fn chat_bodies(&self) -> Vec<Value> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path == "/api/chat")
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
            return Request { path, body };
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

/// A fresh chat folder, removed when the test ends.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "observatory-chat-test-{}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed),
            now_iso().replace([':', '.'], "-")
        ));
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
