//! S8a: `/api/pull` against a scripted fake Ollama on 127.0.0.1 (a random free port).

use crate::*;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

type Handler = Box<dyn FnOnce(&mut TcpStream) + Send>;

/// Serves one connection per handler and returns the raw requests.
fn serve(handlers: Vec<Handler>) -> (SocketAddr, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let join = thread::spawn(move || {
        let mut requests = Vec::new();
        for handler in handlers {
            let (mut stream, _) = listener.accept().unwrap();
            requests.push(read_request(&mut stream));
            handler(&mut stream);
            let _ = stream.flush();
        }
        requests
    });
    (addr, join)
}

fn read_request(stream: &mut TcpStream) -> String {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.read(&mut buf).unwrap();
        data.extend_from_slice(&buf[..n]);
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
            let len = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .map_or(0, |v| v.trim().parse::<usize>().unwrap());
            while data.len() < end + 4 + len {
                let n = stream.read(&mut buf).unwrap();
                data.extend_from_slice(&buf[..n]);
            }
            return String::from_utf8_lossy(&data).into_owned();
        }
        if n == 0 {
            return String::from_utf8_lossy(&data).into_owned();
        }
    }
}

fn head(s: &mut TcpStream) {
    s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n")
        .unwrap();
}

fn send(s: &mut TcpStream, v: Value) -> std::io::Result<()> {
    let mut data = v.to_string().into_bytes();
    data.push(b'\n');
    write!(s, "{:x}\r\n", data.len())?;
    s.write_all(&data)?;
    s.write_all(b"\r\n")?;
    s.flush()
}

fn end(s: &mut TcpStream) {
    let _ = s.write_all(b"0\r\n\r\n");
}

fn layer(digest: &str, total: u64, completed: u64) -> Value {
    json!({ "status": format!("pulling {}", &digest[7..19]), "digest": digest, "total": total, "completed": completed })
}

const A: &str = "sha256:6a0746a1ec1aef3e7ec53868f220ff6e389f6f8ef87a01d77c96807de94ca2aa";
const B: &str = "sha256:4fa551d4f938f68b8c1e6afa9d28befb70e3f33f75d0753248d530364aeea40f";

fn fast() -> PullConfig {
    PullConfig {
        first_byte_timeout: Duration::from_secs(3),
        stall_timeout: Duration::from_secs(2),
        max_line_bytes: 64 * 1024,
    }
}

#[test]
fn a_pull_reports_every_step_and_ends_at_success() {
    let (addr, join) = serve(vec![Box::new(|s| {
        head(s);
        for v in [
            json!({"status": "pulling manifest"}),
            layer(A, 2000, 0),
            layer(A, 2000, 1000),
            layer(B, 100, 100),
            layer(A, 2000, 2000),
            json!({"status": "verifying sha256 digest"}),
            json!({"status": "writing manifest"}),
            json!({"status": "success"}),
            // Anything after success is never read.
            json!({"status": "after the end"}),
        ] {
            // The client hangs up after "success", so the last write may fail.
            let _ = send(s, v);
        }
        end(s);
    })]);
    let client = OllamaClient::new(addr).unwrap();
    let mut seen = Vec::new();
    let mut tally = PullTally::default();
    let outcome = client.pull_model("llama3.2:3b", &CancelToken::new(), &fast(), |p| {
        tally.add(p);
        seen.push(p.clone());
    });
    assert_eq!(outcome, PullOutcome::Completed);
    let statuses: Vec<&str> = seen.iter().map(|p| p.status.as_str()).collect();
    assert_eq!(statuses.first(), Some(&"pulling manifest"));
    assert_eq!(statuses.last(), Some(&"success"));
    assert!(!statuses.contains(&"after the end"));
    assert_eq!(tally.bytes(), (2100, 2100));
    let request = &join.join().unwrap()[0];
    assert!(
        request.starts_with("POST /api/pull HTTP/1.1\r\n"),
        "{request}"
    );
    assert!(request.contains("Host: 127.0.0.1:"), "{request}");
    let body: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(body, json!({ "model": "llama3.2:3b", "stream": true }));
}

#[test]
fn cancelling_mid_download_ends_promptly_as_cancelled() {
    let (addr, _join) = serve(vec![Box::new(|s| {
        head(s);
        let _ = send(s, layer(A, 5_000_000_000, 1_000));
        // Keep the connection open while sending more, as a real download does.
        for i in 0..200u64 {
            thread::sleep(Duration::from_millis(20));
            if send(s, layer(A, 5_000_000_000, 1_000 + i)).is_err() {
                return; // the client hung up
            }
        }
    })]);
    let client = OllamaClient::new(addr).unwrap();
    let cancel = CancelToken::new();
    let trigger = cancel.clone();
    let mut cancelled_at = None;
    let outcome = client.pull_model("qwen3:8b", &cancel, &fast(), |p| {
        if p.completed == Some(1_003) {
            trigger.cancel();
            cancelled_at = Some(Instant::now());
        }
    });
    assert_eq!(outcome, PullOutcome::Cancelled);
    let took = cancelled_at.expect("progress arrived").elapsed();
    assert!(took < Duration::from_millis(1000), "{took:?}");
}

#[test]
fn an_error_line_fails_the_pull_with_ollamas_reason() {
    let (addr, _join) = serve(vec![Box::new(|s| {
        head(s);
        let _ = send(s, json!({"status": "pulling manifest"}));
        let _ = send(
            s,
            json!({"error": "pull model manifest: file does not exist"}),
        );
        end(s);
    })]);
    let client = OllamaClient::new(addr).unwrap();
    let outcome = client.pull_model("no-such-model:1b", &CancelToken::new(), &fast(), |_| {});
    let PullOutcome::Failed(e) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(
        e.message,
        "Ollama could not download no-such-model:1b: pull model manifest: file does not exist"
    );
}

#[test]
fn an_http_refusal_fails_with_its_message() {
    let (addr, _join) = serve(vec![Box::new(|s| {
        let body = json!({"error": "invalid model name"}).to_string();
        let _ = write!(
            s,
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
    })]);
    let client = OllamaClient::new(addr).unwrap();
    let outcome = client.pull_model("x", &CancelToken::new(), &fast(), |_| {});
    assert_eq!(
        outcome,
        PullOutcome::Failed(OllamaError::new(ErrorKind::Http(400), "invalid model name"))
    );
}

#[test]
fn a_download_cut_off_before_success_fails() {
    let (addr, _join) = serve(vec![Box::new(|s| {
        head(s);
        let _ = send(s, layer(A, 2000, 500));
        end(s);
    })]);
    let client = OllamaClient::new(addr).unwrap();
    let outcome = client.pull_model("m:1b", &CancelToken::new(), &fast(), |_| {});
    let PullOutcome::Failed(e) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(e.kind, ErrorKind::Protocol);
    assert!(e.message.contains("before finishing it"), "{}", e.message);
}

#[test]
fn a_stalled_download_times_out() {
    let (addr, _join) = serve(vec![Box::new(|s| {
        head(s);
        let _ = send(s, layer(A, 2000, 500));
        let _ = s.set_read_timeout(Some(Duration::from_secs(6)));
        let mut buf = [0u8; 64];
        while matches!(s.read(&mut buf), Ok(n) if n > 0) {}
    })]);
    let client = OllamaClient::new(addr).unwrap();
    let started = Instant::now();
    let outcome = client.pull_model("m:1b", &CancelToken::new(), &fast(), |_| {});
    let PullOutcome::Failed(e) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(e.kind, ErrorKind::Timeout);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn cloud_models_are_refused_without_contacting_ollama() {
    // Nothing listens here: a connection attempt would fail differently.
    let client = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
    for name in [
        "gpt-oss:120b-cloud",
        "deepseek-v3.1:671b-cloud",
        "kimi:cloud",
    ] {
        let outcome = client.pull_model(name, &CancelToken::new(), &fast(), |_| {});
        let PullOutcome::Failed(e) = outcome else {
            panic!("{outcome:?}")
        };
        assert_eq!(e.kind, ErrorKind::Cloud, "{name}");
    }
}

#[test]
fn progress_text_is_cleaned_and_capped() {
    let (addr, _join) = serve(vec![Box::new(|s| {
        head(s);
        let long = format!("pulling\u{1b}[2J \u{202e}{}", "x".repeat(500));
        let _ = send(
            s,
            json!({"status": long, "digest": "sha256:<script>", "total": 5, "completed": 9}),
        );
        let _ = send(s, json!({"status": "success"}));
        end(s);
    })]);
    let client = OllamaClient::new(addr).unwrap();
    let mut first = None;
    let outcome = client.pull_model("m:1b", &CancelToken::new(), &fast(), |p| {
        first.get_or_insert_with(|| p.clone());
    });
    assert_eq!(outcome, PullOutcome::Completed);
    let p = first.unwrap();
    assert!(!p.status.chars().any(char::is_control), "{:?}", p.status);
    assert!(p.status.chars().count() <= MAX_STATUS_CHARS);
    assert_eq!(p.digest, None, "an odd digest is dropped");
    let mut tally = PullTally::default();
    tally.add(&PullProgress {
        status: String::new(),
        digest: Some("sha256:a".into()),
        total: Some(5),
        completed: Some(9),
    });
    assert_eq!(tally.bytes(), (5, 5), "completed never exceeds total");
}

#[test]
fn only_loopback_is_ever_contacted() {
    assert!(OllamaClient::new("192.168.1.10:11434".parse().unwrap()).is_err());
    assert!(OllamaClient::new("[::1]:11434".parse().unwrap()).is_ok());
}
