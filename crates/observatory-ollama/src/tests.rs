//! Behaviour tests against a scripted fake Ollama on 127.0.0.1 (a random free port).

use crate::*;
use serde_json::{Map, Value, json};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(crate) type Handler = Box<dyn FnOnce(&mut TcpStream) + Send>;

/// Serves one connection per handler, in order, then stops listening. Each handler runs after
/// the full request was read; the join handle returns the raw requests.
pub(crate) fn serve(handlers: Vec<Handler>) -> (SocketAddr, JoinHandle<Vec<String>>) {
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

pub(crate) fn read_request(stream: &mut TcpStream) -> String {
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

pub(crate) fn json_reply(status: u16, body: &Value) -> Handler {
    let body = body.to_string();
    Box::new(move |s| {
        write!(
            s,
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    })
}

pub(crate) fn chunk(s: &mut TcpStream, data: &[u8]) {
    write!(s, "{:x}\r\n", data.len()).unwrap();
    s.write_all(data).unwrap();
    s.write_all(b"\r\n").unwrap();
    s.flush().unwrap();
}

fn stream_head(s: &mut TcpStream) {
    s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n")
        .unwrap();
}

fn end_chunks(s: &mut TcpStream) {
    s.write_all(b"0\r\n\r\n").unwrap();
}

fn line(v: Value) -> Vec<u8> {
    let mut l = v.to_string().into_bytes();
    l.push(b'\n');
    l
}

fn done_line(reason: &str) -> Vec<u8> {
    line(json!({
        "done": true, "done_reason": reason,
        "prompt_eval_count": 12, "eval_count": 50,
        "total_duration": 3_000_000_000u64, "load_duration": 1_000_000_000u64,
        "prompt_eval_duration": 200_000_000u64, "eval_duration": 1_000_000_000u64,
    }))
}

/// A handler that sends nothing and keeps the connection open until the client gives up and
/// closes it (or 10 s pass). Unlike a fixed sleep, the server can never hang up first on a
/// slow machine, which would turn the client's timeout into a "connection closed" error.
pub(crate) fn silent_until_the_client_leaves() -> Handler {
    Box::new(|s| {
        let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
        let mut buf = [0u8; 256];
        while matches!(s.read(&mut buf), Ok(n) if n > 0) {}
    })
}

pub(crate) fn fast_config() -> StreamConfig {
    StreamConfig {
        first_byte_timeout: Duration::from_secs(3),
        stall_timeout: Duration::from_secs(3),
        retry: RetryPolicy {
            max_attempts: 3,
            initial_delay: Duration::from_millis(10),
            multiplier: 1.5,
            max_delay: Duration::from_millis(50),
        },
        max_line_bytes: 1024 * 1024,
    }
}

fn run(addr: SocketAddr, config: &StreamConfig) -> (TurnOutcome, Vec<ChatEvent>) {
    let client = OllamaClient::new(addr).unwrap();
    let mut events = Vec::new();
    let outcome = client.stream_chat(&json!({"model": "m"}), &CancelToken::new(), config, |e| {
        events.push(e)
    });
    (outcome, events)
}

pub(crate) fn finished_count(events: &[ChatEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, ChatEvent::TurnFinished { .. }))
        .count()
}

pub(crate) fn text(events: &[ChatEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::TextDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

// ---- Streaming ---------------------------------------------------------------------------

#[test]
fn streams_text_and_reasoning_split_anywhere_including_inside_utf8() {
    let (addr, server) = serve(vec![Box::new(|s| {
        stream_head(s);
        let mut all = line(json!({"message": {"role": "assistant", "thinking": "hmm "}}));
        all.extend(line(json!({"message": {"content": "Héllo "}})));
        all.extend(line(json!({"message": {"content": "wörld ✓"}})));
        all.extend(done_line("stop"));
        // Chunks of 7 bytes split lines and multi-byte characters at arbitrary points.
        for piece in all.chunks(7) {
            chunk(s, piece);
        }
        end_chunks(s);
    })]);
    let (outcome, events) = run(addr, &fast_config());
    assert_eq!(outcome.reason, FinishReason::Completed, "{outcome:?}");
    assert_eq!(text(&events), "Héllo wörld ✓");
    assert!(events.contains(&ChatEvent::ReasoningDelta {
        text: "hmm ".into()
    }));
    assert_eq!(events.first(), Some(&ChatEvent::TurnStarted));
    assert!(matches!(
        events.last(),
        Some(ChatEvent::TurnFinished { .. })
    ));
    assert_eq!(finished_count(&events), 1);

    let s = &outcome.stats;
    assert_eq!(s.prompt_tokens, Some(12));
    assert_eq!(s.output_tokens, Some(50));
    assert_eq!(s.total_ms, Some(3000));
    assert_eq!(s.load_ms, Some(1000));
    assert_eq!(s.eval_ms, Some(1000));
    assert_eq!(s.decode_tokens_per_sec, Some(50.0));
    assert!(s.time_to_first_token_ms.is_some());
    let request = &server.join().unwrap()[0];
    assert!(
        request.starts_with("POST /api/chat HTTP/1.1\r\n"),
        "{request}"
    );
}

#[test]
fn length_means_max_tokens_and_missing_stats_stay_none() {
    let (addr, _s) = serve(vec![Box::new(|s| {
        stream_head(s);
        chunk(s, &line(json!({"message": {"content": "cut"}})));
        chunk(s, &line(json!({"done": true, "done_reason": "length"})));
        end_chunks(s);
    })]);
    let (outcome, events) = run(addr, &fast_config());
    assert_eq!(outcome.reason, FinishReason::MaxTokens);
    let s = &outcome.stats;
    assert_eq!(
        (s.prompt_tokens, s.output_tokens, s.total_ms, s.eval_ms),
        (None, None, None, None)
    );
    assert_eq!(s.decode_tokens_per_sec, None);
    assert_eq!(finished_count(&events), 1);
}

#[test]
fn tool_calls_become_events() {
    let (addr, _s) = serve(vec![Box::new(|s| {
        stream_head(s);
        chunk(
            s,
            &line(json!({"message": {"content": "", "tool_calls": [
                {"function": {"name": "read_file", "arguments": {"path": "a.txt"}}}
            ]}})),
        );
        chunk(s, &done_line("stop"));
        end_chunks(s);
    })]);
    let (_, events) = run(addr, &fast_config());
    assert!(events.contains(&ChatEvent::ToolCall {
        name: "read_file".into(),
        arguments: json!({"path": "a.txt"})
    }));
}

#[test]
fn streamed_tool_arguments_share_the_text_and_reasoning_budget() {
    let (addr, server) = serve(vec![Box::new(|s| {
        stream_head(s);
        let text = "x".repeat(768 * 1024);
        for _ in 0..2 {
            chunk(
                s,
                &line(json!({"message": {"thinking": text, "content": "ok"}})),
            );
        }
        for _ in 0..4 {
            chunk(
                s,
                &line(json!({"message": {"tool_calls": [
                    {"function": {"name": "read_file", "arguments": {"path": text}}}
                ]}})),
            );
        }
    })]);
    let (outcome, events) = run(addr, &fast_config());
    server.join().unwrap();
    assert_eq!(outcome.reason, FinishReason::Failed);
    assert!(outcome.error.unwrap().message.contains("4 MB"));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, ChatEvent::ToolCall { .. }))
            .count(),
        3
    );
}

#[test]
fn streamed_tool_count_is_cumulative_and_rejects_the_overflow_before_emitting() {
    let (addr, server) = serve(vec![Box::new(|s| {
        stream_head(s);
        for _ in 0..=MAX_TOOL_CALLS_PER_RESPONSE {
            chunk(
                s,
                &line(json!({"message": {"tool_calls": [
                    {"function": {"name": "read_file", "arguments": {"path": "a"}}}
                ]}})),
            );
        }
    })]);
    let (outcome, events) = run(addr, &fast_config());
    server.join().unwrap();
    assert_eq!(outcome.reason, FinishReason::Failed);
    assert!(outcome.error.unwrap().message.contains("10 tool calls"));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, ChatEvent::ToolCall { .. }))
            .count(),
        MAX_TOOL_CALLS_PER_RESPONSE
    );
}

#[test]
fn error_line_mid_stream_fails_the_turn_with_its_message() {
    let (addr, _s) = serve(vec![Box::new(|s| {
        stream_head(s);
        chunk(s, &line(json!({"message": {"content": "partial"}})));
        chunk(s, &line(json!({"error": "model runner crashed"})));
        end_chunks(s);
    })]);
    let (outcome, events) = run(addr, &fast_config());
    assert_eq!(outcome.reason, FinishReason::Failed);
    assert_eq!(outcome.error.unwrap().message, "model runner crashed");
    let error_at = events
        .iter()
        .position(|e| matches!(e, ChatEvent::Error { .. }))
        .unwrap();
    assert_eq!(
        error_at + 1,
        events.len() - 1,
        "Error comes right before TurnFinished"
    );
    assert_eq!(finished_count(&events), 1);
}

#[test]
fn a_stream_that_ends_without_done_fails() {
    let (addr, _s) = serve(vec![Box::new(|s| {
        stream_head(s);
        chunk(s, &line(json!({"message": {"content": "half"}})));
        end_chunks(s);
    })]);
    let (outcome, _) = run(addr, &fast_config());
    assert_eq!(outcome.reason, FinishReason::Failed);
}

#[test]
fn cancel_mid_stream_finishes_cancelled_promptly() {
    let (addr, _s) = serve(vec![Box::new(|s| {
        stream_head(s);
        chunk(s, &line(json!({"message": {"content": "first"}})));
        thread::sleep(Duration::from_secs(3)); // keeps the connection open, sending nothing
    })]);
    let client = OllamaClient::new(addr).unwrap();
    let cancel = CancelToken::new();
    let trigger = cancel.clone();
    let mut cancelled_at = None;
    let mut events = Vec::new();
    let outcome = client.stream_chat(&json!({}), &cancel, &fast_config(), |e| {
        if matches!(e, ChatEvent::TextDelta { .. }) {
            trigger.cancel();
            cancelled_at = Some(Instant::now());
        }
        events.push(e);
    });
    let took = cancelled_at.unwrap().elapsed();
    assert_eq!(outcome.reason, FinishReason::Cancelled);
    assert!(outcome.error.is_none());
    assert!(took < Duration::from_millis(1000), "{took:?}");
    assert!(!events.iter().any(|e| matches!(e, ChatEvent::Error { .. })));
    assert_eq!(finished_count(&events), 1);
}

#[test]
fn cancelled_before_start_still_finishes_once() {
    let client = OllamaClient::default_local();
    let cancel = CancelToken::new();
    cancel.cancel();
    let mut events = Vec::new();
    let outcome = client.stream_chat(&json!({}), &cancel, &fast_config(), |e| events.push(e));
    assert_eq!(outcome.reason, FinishReason::Cancelled);
    assert_eq!(events.len(), 2);
}

#[test]
fn stall_timeout_fires_only_after_the_stream_has_started() {
    let config = StreamConfig {
        first_byte_timeout: Duration::from_secs(3),
        stall_timeout: Duration::from_millis(300),
        ..fast_config()
    };
    // Slow first byte (model loading) is fine even though it exceeds the stall timeout...
    let (addr, _s) = serve(vec![Box::new(|s| {
        thread::sleep(Duration::from_millis(800));
        stream_head(s);
        chunk(s, &line(json!({"message": {"content": "ok"}})));
        chunk(s, &done_line("stop"));
        end_chunks(s);
    })]);
    assert_eq!(run(addr, &config).0.reason, FinishReason::Completed);

    // ...but silence after the first chunk is a stall.
    let (addr, _s) = serve(vec![Box::new(|s| {
        stream_head(s);
        chunk(s, &line(json!({"message": {"content": "ok"}})));
        thread::sleep(Duration::from_secs(2));
    })]);
    let started = Instant::now();
    let (outcome, events) = run(addr, &config);
    assert_eq!(outcome.reason, FinishReason::Failed);
    assert_eq!(outcome.error.unwrap().kind, ErrorKind::Timeout);
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(finished_count(&events), 1);
}

#[test]
fn first_byte_timeout_fails_a_silent_server() {
    let config = StreamConfig {
        first_byte_timeout: Duration::from_millis(300),
        ..fast_config()
    };
    let (addr, _s) = serve(vec![Box::new(|_| thread::sleep(Duration::from_secs(2)))]);
    let (outcome, _) = run(addr, &config);
    assert_eq!(outcome.error.unwrap().kind, ErrorKind::Timeout);
}

#[test]
fn busy_replies_are_retried_before_any_content() {
    let ok: Handler = Box::new(|s| {
        stream_head(s);
        chunk(s, &line(json!({"message": {"content": "after retry"}})));
        chunk(s, &done_line("stop"));
        end_chunks(s);
    });
    let (addr, server) = serve(vec![
        json_reply(503, &json!({"error": "server busy"})),
        json_reply(429, &json!({"error": "too many requests"})),
        ok,
    ]);
    let (outcome, events) = run(addr, &fast_config());
    assert_eq!(outcome.reason, FinishReason::Completed);
    assert_eq!(text(&events), "after retry");
    assert_eq!(server.join().unwrap().len(), 3);
    // Review (2026-12-17): Ollama received all three; only the last one streamed.
    assert_eq!(outcome.answered_attempts, [1, 2, 3]);
    assert!(outcome.streamed);
    assert_eq!(outcome.delivery(), crate::Delivery::Answered);
    // S5 (D16): each retry is announced before its wait and recorded in the outcome.
    let retries: Vec<(u32, u32, String)> = events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Retry {
                attempt,
                max_attempts,
                message,
                ..
            } => Some((*attempt, *max_attempts, message.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        retries,
        [
            (2, 3, "Ollama is busy, retrying (2 of 3)…".to_owned()),
            (3, 3, "Ollama is busy, retrying (3 of 3)…".to_owned()),
        ]
    );
    assert_eq!(
        outcome
            .retries
            .iter()
            .map(|r| (r.attempt, r.error.as_str()))
            .collect::<Vec<_>>(),
        [(1, "server busy"), (2, "too many requests")]
    );
    // The retries come before anything was streamed.
    let first_text = events
        .iter()
        .position(|e| matches!(e, ChatEvent::TextDelta { .. }))
        .unwrap();
    let last_retry = events
        .iter()
        .rposition(|e| matches!(e, ChatEvent::Retry { .. }))
        .unwrap();
    assert!(last_retry < first_text);
}

#[test]
fn a_failed_model_load_is_not_retried() {
    // HTTP 500 is also Ollama's answer to a model that cannot load: retrying only repeats it.
    let (addr, server) = serve(vec![json_reply(
        500,
        &json!({"error": "model requires more system memory (12 GiB) than is available (8 GiB)"}),
    )]);
    let (outcome, events) = run(addr, &fast_config());
    assert_eq!(outcome.error.unwrap().kind, ErrorKind::Http(500));
    assert!(outcome.retries.is_empty());
    assert!(!events.iter().any(|e| matches!(e, ChatEvent::Retry { .. })));
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn no_policy_makes_more_than_three_attempts() {
    let config = StreamConfig {
        retry: RetryPolicy {
            max_attempts: 10,
            ..fast_config().retry
        },
        ..fast_config()
    };
    let busy = || json_reply(503, &json!({"error": "server busy"}));
    // A fourth handler would accept a fourth connection; it must never be used.
    let (addr, _server) = serve(vec![busy(), busy(), busy(), busy()]);
    let (outcome, events) = run(addr, &config);
    assert_eq!(outcome.retries.len(), 2);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, ChatEvent::Retry { .. }))
            .count(),
        2
    );
}

#[test]
fn a_stream_cut_after_content_is_never_retried() {
    // Content arrived, then the server broke off: the turn fails, nothing is sent again.
    let cut: Handler = Box::new(|s| {
        stream_head(s);
        chunk(s, &line(json!({"message": {"content": "partial"}})));
    });
    let (addr, server) = serve(vec![cut]);
    let (outcome, events) = run(addr, &fast_config());
    assert_eq!(outcome.reason, FinishReason::Failed);
    assert!(outcome.retries.is_empty());
    assert!(!events.iter().any(|e| matches!(e, ChatEvent::Retry { .. })));
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn cancel_during_a_retry_wait_ends_the_turn_cancelled() {
    let config = StreamConfig {
        retry: RetryPolicy {
            initial_delay: Duration::from_secs(5),
            ..fast_config().retry
        },
        ..fast_config()
    };
    let (addr, _server) = serve(vec![json_reply(503, &json!({"error": "server busy"}))]);
    let client = OllamaClient::new(addr).unwrap();
    let cancel = CancelToken::new();
    let mut events = Vec::new();
    let started = Instant::now();
    let outcome = client.stream_chat(&json!({}), &cancel, &config, |e| {
        if matches!(e, ChatEvent::Retry { .. }) {
            cancel.cancel();
        }
        events.push(e);
    });
    assert_eq!(outcome.reason, FinishReason::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(finished_count(&events), 1);
}

#[test]
fn retries_stop_at_the_attempt_limit() {
    let busy = || json_reply(503, &json!({"error": "server busy"}));
    let (addr, server) = serve(vec![busy(), busy(), busy()]);
    let (outcome, _) = run(addr, &fast_config());
    let error = outcome.error.unwrap();
    assert_eq!(
        (error.kind, error.message.as_str()),
        (ErrorKind::Http(503), "server busy")
    );
    assert_eq!(server.join().unwrap().len(), 3);
}

#[test]
fn other_http_errors_are_not_retried() {
    let (addr, server) = serve(vec![json_reply(
        404,
        &json!({"error": "model 'x' not found"}),
    )]);
    let (outcome, _) = run(addr, &fast_config());
    let error = outcome.error.unwrap();
    assert_eq!(error.kind, ErrorKind::Http(404));
    assert_eq!(error.message, "model 'x' not found");
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn nothing_listening_is_retried_visibly_then_fails() {
    // D16: "connection refused" is how Ollama looks while it starts, so it is retried, at most
    // three attempts in all, each one announced.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let started = Instant::now();
    let (outcome, events) = run(port, &fast_config());
    let error = outcome.error.clone().unwrap();
    assert_eq!(error.kind, ErrorKind::NotRunning);
    assert_eq!(error.message, "Ollama is not running");
    assert_eq!(outcome.retries.len(), 2);
    // Nothing was listening, so nothing could have arrived: not sent (review 2026-12-17).
    assert!(!outcome.attempted);
    assert!(outcome.answered_attempts.is_empty() && !outcome.streamed);
    assert_eq!(outcome.delivery(), crate::Delivery::NotSent);
    let notices: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Retry { message, .. } => Some(message.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        notices,
        [
            "Ollama is not answering yet (it may be starting), retrying (2 of 3)…",
            "Ollama is not answering yet (it may be starting), retrying (3 of 3)…",
        ]
    );
    // Windows answers a closed port after about 2 s of its own retries, so three attempts
    // take about 6 s there; the bound only checks that the waits stay short.
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_silent_server_is_retried_before_the_first_byte_only() {
    // The fake serves one connection at a time: the second attempt waits in the backlog until
    // the silent first handler sees the client give up, then gets its answer at once.
    let config = StreamConfig {
        first_byte_timeout: Duration::from_millis(400),
        ..fast_config()
    };
    let ok: Handler = Box::new(|s| {
        stream_head(s);
        chunk(s, &line(json!({"message": {"content": "late"}})));
        chunk(s, &done_line("stop"));
        end_chunks(s);
    });
    let (addr, server) = serve(vec![silent_until_the_client_leaves(), ok]);
    let (outcome, events) = run(addr, &config);
    assert_eq!(outcome.reason, FinishReason::Completed);
    assert_eq!(text(&events), "late");
    assert_eq!(outcome.retries.len(), 1);
    assert_eq!(server.join().unwrap().len(), 2);
    // The silent first attempt was sent but never answered.
    assert_eq!(outcome.sent_attempts, [1, 2]);
    assert_eq!(outcome.answered_attempts, [2]);
}

#[test]
fn a_silent_server_leaves_delivery_unconfirmed() {
    // Connected and sent, but no answer came: it may have arrived (review 2026-12-17).
    let mut config = StreamConfig {
        first_byte_timeout: Duration::from_millis(300),
        ..fast_config()
    };
    config.retry.max_attempts = 1;
    let (addr, server) = serve(vec![silent_until_the_client_leaves()]);
    let (outcome, _) = run(addr, &config);
    assert_eq!(outcome.error.as_ref().unwrap().kind, ErrorKind::Timeout);
    assert!(outcome.attempted && outcome.answered_attempts.is_empty());
    assert_eq!(outcome.delivery(), crate::Delivery::Unconfirmed);
    server.join().unwrap();
}

#[test]
fn a_request_refused_before_sending_is_never_attempted() {
    let client = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
    let outcome = client.stream_chat_attempts(
        &CancelToken::new(),
        &fast_config(),
        || Err(OllamaError::new(ErrorKind::RequestRefused, "changed")),
        |_| {},
    );
    assert!(!outcome.attempted);
    assert!(outcome.sent_attempts.is_empty() && outcome.answered_attempts.is_empty());
    assert_eq!(outcome.delivery(), crate::Delivery::NotSent);
}

#[test]
fn retry_delays_grow_and_are_capped() {
    // D16: 1 s, 2 s, then capped at 4 s; three attempts at most.
    let p = RetryPolicy::default();
    assert_eq!(p.max_attempts, 3);
    assert_eq!(p.delay_after(1), Duration::from_secs(1));
    assert_eq!(p.delay_after(2), Duration::from_secs(2));
    assert_eq!(p.delay_after(3), Duration::from_secs(4));
    assert_eq!(p.delay_after(9), Duration::from_secs(4));
}

#[test]
fn over_long_stream_line_is_rejected_without_panic() {
    let (addr, _s) = serve(vec![Box::new(|s| {
        stream_head(s);
        for _ in 0..20 {
            chunk(s, &[b'x'; 64 * 1024]);
        }
        end_chunks(s);
    })]);
    let config = StreamConfig {
        max_line_bytes: 256 * 1024,
        ..fast_config()
    };
    let (outcome, _) = run(addr, &config);
    assert_eq!(outcome.error.unwrap().kind, ErrorKind::Protocol);
}

// ---- Transport -----------------------------------------------------------------------------

#[test]
fn only_loopback_addresses_are_accepted() {
    let err = OllamaClient::new("192.168.1.10:11434".parse().unwrap()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::NotLoopback);
    assert!(OllamaClient::new("[::1]:11434".parse().unwrap()).is_ok());
    assert!(OllamaClient::new("127.0.0.2:11434".parse().unwrap()).is_ok());
}

#[test]
fn bodies_by_length_and_by_close_both_work() {
    let (addr, server) = serve(vec![
        json_reply(200, &json!({"version": "0.13.0"})),
        Box::new(|s| {
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"version\":\"0.14.1\"}")
                .unwrap();
        }),
    ]);
    let client = OllamaClient::new(addr).unwrap();
    assert_eq!(client.version().unwrap().as_deref(), Some("0.13.0"));
    assert_eq!(client.version().unwrap().as_deref(), Some("0.14.1"));
    let requests = server.join().unwrap();
    assert!(requests[0].starts_with("GET /api/version HTTP/1.1\r\n"));
    assert!(requests[0].contains(&format!("Host: {addr}")));
}

#[test]
fn redirects_are_refused() {
    let (addr, _s) = serve(vec![Box::new(|s| {
        s.write_all(
            b"HTTP/1.1 302 Found\r\nLocation: http://example.com/\r\nContent-Length: 0\r\n\r\n",
        )
        .unwrap();
    })]);
    let err = OllamaClient::new(addr).unwrap().version().unwrap_err();
    assert_eq!(err.kind, ErrorKind::Protocol);
    assert!(err.message.contains("redirect"), "{}", err.message);
}

#[test]
fn oversized_headers_and_non_http_replies_are_rejected() {
    let (addr, _s) = serve(vec![
        Box::new(|s| {
            s.write_all(b"HTTP/1.1 200 OK\r\n").unwrap();
            let filler = format!("X-Filler: {}\r\n", "a".repeat(1000));
            for _ in 0..80 {
                if s.write_all(filler.as_bytes()).is_err() {
                    break;
                }
            }
        }),
        Box::new(|s| {
            let _ = s.write_all(b"SSH-2.0-OpenSSH\r\n\r\n");
        }),
    ]);
    let client = OllamaClient::new(addr).unwrap();
    assert_eq!(client.version().unwrap_err().kind, ErrorKind::Protocol);
    assert_eq!(client.version().unwrap_err().kind, ErrorKind::Protocol);
}

#[test]
fn http_errors_without_a_json_body_get_a_plain_message() {
    let (addr, _s) = serve(vec![Box::new(|s| {
        s.write_all(b"HTTP/1.1 500 Oops\r\nContent-Length: 4\r\n\r\noops")
            .unwrap();
    })]);
    let err = OllamaClient::new(addr).unwrap().version().unwrap_err();
    assert_eq!(err.message, "Ollama replied 500");
}

// ---- Discovery -----------------------------------------------------------------------------

#[test]
fn model_list_drops_cloud_models_and_sorts_by_name() {
    let (addr, _s) = serve(vec![json_reply(
        200,
        &json!({"models": [
            {"name": "zeta:latest", "size": 10, "details": {"family": "gemma", "parameter_size": "4B", "quantization_level": "Q4_K_S"}},
            {"name": "gpt-oss:120b-cloud", "size": 1},
            {"name": "remote:latest", "remote_host": "https://ollama.com"},
            {"model": "alpha:8k"},
            {"name": "kimi:cloud"},
        ]}),
    )]);
    let models = OllamaClient::new(addr).unwrap().list_models().unwrap();
    let names: Vec<_> = models.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["alpha:8k", "zeta:latest"]);
    assert_eq!(models[1].quantization.as_deref(), Some("Q4_K_S"));
    assert_eq!(models[0].size, None, "unknown stays None");
}

#[test]
fn cloud_detection_matches_local_rules() {
    let none = Value::Null;
    assert!(is_cloud_model("x:cloud", &none));
    assert!(is_cloud_model("x-cloud", &none));
    assert!(is_cloud_model("CLOUD", &none));
    assert!(!is_cloud_model("soundcloud-helper:latest", &none));
    assert!(!is_cloud_model("mycloud", &none));
    assert!(is_cloud_model("x", &json!({"remote_model": "y"})));
    assert!(!is_cloud_model("x", &json!({"remote_model": null})));
}

#[test]
fn model_details_read_capabilities_context_and_parameters() {
    let (addr, server) = serve(vec![json_reply(
        200,
        &json!({
            "details": {"family": "gemma3", "parameter_size": "4.3B", "quantization_level": "Q4_K_M", "format": "gguf"},
            "model_info": {"general.architecture": "gemma3", "gemma3.context_length": 131072,
                "gemma3.block_count": 34, "gemma3.attention.head_count": 8,
                "gemma3.attention.head_count_kv": [4, 4, 2], "gemma3.embedding_length": 2560,
                "gemma3.attention.key_length": 256},
            "capabilities": ["completion", "vision", "thinking"],
            "parameters": "num_ctx 8192\nstop \"<end_of_turn>\"\nstop \"<eos>\"\ntemperature 1\ntop_k 64",
        }),
    )]);
    let d = OllamaClient::new(addr)
        .unwrap()
        .model_details("gemma3:4b")
        .unwrap();
    assert_eq!(d.max_context, Some(131_072));
    assert_eq!(d.configured_context, Some(8192));
    assert!(d.vision && d.thinking && !d.tools);
    assert_eq!(d.parameters["stop"], json!(["<end_of_turn>", "<eos>"]));
    assert_eq!(d.parameters["top_k"], json!(64.0));
    // The attention shape (a per-layer list counts as its largest value).
    assert_eq!(
        d.shape,
        crate::ModelShape {
            layers: Some(34),
            heads: Some(8),
            kv_heads: Some(4),
            embedding: Some(2560),
            key_length: Some(256),
            value_length: None,
            ..Default::default()
        }
    );
    let request = &server.join().unwrap()[0];
    assert!(request.ends_with(r#"{"model":"gemma3:4b"}"#), "{request}");
}

#[test]
fn model_details_keep_per_layer_cache_metadata() {
    let recurrent = |layers| (1..=layers).map(|i| i % 4 != 0).collect::<Vec<_>>();
    let sliding = (1..=48).map(|i| i % 6 != 0).collect::<Vec<_>>();
    let kv_heads = sliding
        .iter()
        .map(|&slide| if slide { 8 } else { 1 })
        .collect::<Vec<_>>();
    let compression: Vec<_> = (0..41)
        .map(|i| if i % 4 == 3 || i == 40 { 4 } else { 0 })
        .collect();
    let fixtures = [
        json!({
            "general.architecture": "qwen35",
            "qwen35.block_count": 32,
            "qwen35.attention.head_count": 16,
            "qwen35.attention.head_count_kv": 4,
            "qwen35.attention.key_length": 256, "qwen35.attention.value_length": 256,
            "qwen35.full_attention_interval": 4,
            "qwen35.attention.recurrent_layers": recurrent(32),
        }),
        json!({
            "general.architecture": "qwen4exp",
            "qwen4exp.block_count": 41,
            "qwen4exp.attention.head_count_kv": 2,
            "qwen4exp.attention.key_length": 256, "qwen4exp.attention.value_length": 256,
            "qwen4exp.full_attention_interval": 4,
            "qwen4exp.attention.recurrent_layers": recurrent(41),
            "qwen4exp.attention.compress_ratios": compression,
        }),
        json!({
            "general.architecture": "gemma4",
            "gemma4.block_count": 48,
            "gemma4.attention.head_count": 16,
            "gemma4.attention.head_count_kv": kv_heads,
            "gemma4.attention.key_length": 512, "gemma4.attention.value_length": 512,
            "gemma4.attention.key_length_swa": 256, "gemma4.attention.value_length_swa": 256,
            "gemma4.attention.sliding_window": 1024,
            "gemma4.attention.sliding_window_pattern": sliding,
            "gemma4.attention.shared_kv_layers": 0,
        }),
    ];
    let (addr, server) = serve(
        fixtures
            .iter()
            .map(|info| json_reply(200, &json!({"model_info": info})))
            .collect(),
    );
    let client = OllamaClient::new(addr).unwrap();
    for (name, layers, heads) in [("qwen35", 32, 4), ("qwen4exp", 41, 2)] {
        let shape = client.model_details(name).unwrap().shape;
        assert_eq!(shape.recurrent_layers, Some(recurrent(layers)));
        assert_eq!(shape.kv_heads, Some(heads));
        assert_eq!(
            (shape.key_length, shape.value_length),
            (Some(256), Some(256))
        );
    }
    let gemma = client.model_details("gemma4").unwrap().shape;
    assert_eq!(gemma.kv_heads, Some(8));
    assert_eq!(gemma.kv_heads_by_layer, Some(kv_heads));
    assert_eq!(gemma.sliding_window_pattern, Some(sliding));
    assert_eq!(gemma.sliding_window, Some(1024));
    assert_eq!(
        (gemma.key_length_swa, gemma.value_length_swa),
        (Some(256), Some(256))
    );
    server.join().unwrap();
}

#[test]
fn model_details_infer_recurrent_layers_from_the_full_attention_interval() {
    let (addr, server) = serve(vec![json_reply(
        200,
        &json!({
            "model_info": {
                "general.architecture": "qwen35",
                "qwen35.block_count": 32,
                "qwen35.full_attention_interval": 4
            }
        }),
    )]);
    let shape = OllamaClient::new(addr)
        .unwrap()
        .model_details("qwen3.5:9b")
        .unwrap()
        .shape;
    assert_eq!(
        shape.recurrent_layers,
        Some([true, true, true, false].repeat(8))
    );
    server.join().unwrap();
}

#[test]
fn model_details_refuse_cloud_models() {
    let (addr, _s) = serve(vec![json_reply(
        200,
        &json!({"remote_host": "https://ollama.com"}),
    )]);
    let err = OllamaClient::new(addr)
        .unwrap()
        .model_details("x")
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Cloud);
}

#[test]
fn parameters_text_parses_like_local() {
    let p =
        parse_parameters("num_ctx 4096\n\n  temperature 0.7 \nstop \"a b\"\nweird\nname \"hello\"");
    assert_eq!(p["num_ctx"], json!(4096.0));
    assert_eq!(p["temperature"], json!(0.7));
    assert_eq!(p["stop"], json!(["a b"]));
    assert_eq!(p["name"], json!("hello"));
    assert!(!p.contains_key("weird"));
    assert!(parse_parameters("").is_empty());
}

#[test]
fn loaded_models_and_unload() {
    let (addr, server) = serve(vec![
        json_reply(
            200,
            &json!({"models": [{"name": "a:1", "size": 5, "size_vram": 4, "context_length": 8192, "expires_at": "2026-12-09T10:00:00Z"}]}),
        ),
        json_reply(200, &json!({"done": true})),
    ]);
    let client = OllamaClient::new(addr).unwrap();
    let loaded = client.loaded_models().unwrap();
    assert_eq!(loaded[0].size_vram, Some(4));
    assert_eq!(loaded[0].context_length, Some(8192));
    client.unload_model("a:1").unwrap();
    let requests = server.join().unwrap();
    assert!(requests[1].starts_with("POST /api/generate"));
    assert!(
        requests[1].ends_with(r#"{"keep_alive":0,"model":"a:1"}"#),
        "{}",
        requests[1]
    );
}

// ---- Request building ----------------------------------------------------------------------

fn msg(role: &str, content: &str) -> HistoryMessage {
    HistoryMessage {
        role: role.into(),
        content: content.into(),
        images: Vec::new(),
    }
}

#[test]
fn chat_request_keeps_only_real_turns() {
    let mut with_image = msg("user", "look");
    with_image.images = vec!["aGk=".into()];
    let mut assistant_with_image = msg("assistant", "seen");
    assistant_with_image.images = vec!["bm8=".into()];
    let request = build_chat_request(&ChatRequestInput {
        model: "m".into(),
        system_prompt: Some("Be brief.".into()),
        history: vec![
            msg("user", "hi"),
            msg("assistant", ""), // stopped before any text
            msg("tool", "ignored"),
            with_image,
            assistant_with_image,
        ],
        ..Default::default()
    });
    assert_eq!(
        request["messages"],
        json!([
            {"role": "system", "content": "Be brief."},
            {"role": "user", "content": "hi"},
            {"role": "user", "content": "look", "images": ["aGk="]},
            {"role": "assistant", "content": "seen"},
        ])
    );
    assert_eq!(request["stream"], json!(true));
    // S5 (D14): Ollama must refuse an over-long prompt, never cut it silently.
    assert_eq!(request["truncate"], json!(false));
    assert!(
        request.get("think").is_none(),
        "think only for thinking models"
    );
    assert!(request.get("tools").is_none());
    assert!(request.get("options").is_none());
}

#[test]
fn blank_system_prompt_is_left_out_and_think_is_sent_when_supported() {
    let request = build_chat_request(&ChatRequestInput {
        model: "m".into(),
        system_prompt: Some("   ".into()),
        supports_thinking: true,
        think: false,
        tools: vec![json!({"type": "function"})],
        ..Default::default()
    });
    assert_eq!(request["messages"], json!([]));
    assert_eq!(request["think"], json!(false));
    assert_eq!(request["tools"], json!([{"type": "function"}]));
}

#[test]
fn summaries_replace_exactly_the_messages_they_cover() {
    let request = build_chat_request(&ChatRequestInput {
        model: "m".into(),
        system_prompt: Some("Sys".into()),
        history: vec![
            msg("user", "u1"),
            msg("assistant", "a1"),
            msg("user", "u2"),
            msg("assistant", "a2"),
            msg("user", "u3"),
        ],
        summaries: vec![SummarySpan {
            compacted: false,
            first: 0,
            last: 3,
            text: "They greeted twice.".into(),
        }],
        ..Default::default()
    });
    let messages = request["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3, "{messages:?}");
    assert_eq!(messages[0], json!({"role": "system", "content": "Sys"}));
    assert_eq!(messages[1]["role"], "user");
    let summary = messages[1]["content"].as_str().unwrap();
    assert!(summary.starts_with("[Summary of earlier messages 1–4 of this chat"));
    assert!(summary.ends_with("They greeted twice."));
    assert_eq!(messages[2], json!({"role": "user", "content": "u3"}));
    for covered in ["u1", "a1", "u2", "a2"] {
        assert!(!request.to_string().contains(&format!("\"{covered}\"")));
    }
    assert_eq!(request["truncate"], json!(false));
}

#[test]
fn a_context_overflow_refusal_becomes_a_typed_error() {
    // The exact body Ollama 0.40.21 sent in the D14 experiment.
    let (addr, _server) = serve(vec![json_reply(
        400,
        &json!({"error": "request (2434 tokens) exceeds the available context size (2048 tokens), try increasing it"}),
    )]);
    let (outcome, events) = run(addr, &fast_config());
    let error = outcome.error.unwrap();
    assert_eq!(
        error.kind,
        ErrorKind::ContextOverflow {
            needed: Some(2434),
            available: Some(2048)
        }
    );
    assert!(error.message.contains("needs about 2,434 tokens"));
    assert!(error.message.contains("room for 2,048"));
    assert!(error.message.contains("Nothing was cut"));
    assert!(!error.retryable());
    assert!(outcome.retries.is_empty(), "an overflow is never retried");
    let overflow = events.iter().find_map(|e| match e {
        ChatEvent::Error { overflow, .. } => overflow.clone(),
        _ => None,
    });
    assert_eq!(overflow, Some(json!({"needed": 2434, "available": 2048})));
}

#[test]
fn overflow_wording_without_numbers_and_in_the_stream() {
    let e =
        OllamaError::context_overflow("input length is longer than the context length").unwrap();
    assert_eq!(
        e.kind,
        ErrorKind::ContextOverflow {
            needed: None,
            available: None
        }
    );
    assert!(OllamaError::context_overflow("model not found").is_none());
    // An error line inside an accepted stream is typed the same way.
    let mid: Handler = Box::new(|s| {
        stream_head(s);
        chunk(
            s,
            &line(
                json!({"error": "request (9000 tokens) exceeds the available context size (8192 tokens)"}),
            ),
        );
        end_chunks(s);
    });
    let (addr, _server) = serve(vec![mid]);
    let (outcome, _) = run(addr, &fast_config());
    assert_eq!(
        outcome.error.unwrap().kind,
        ErrorKind::ContextOverflow {
            needed: Some(9000),
            available: Some(8192)
        }
    );
}

fn details(name: &str, configured: Option<u64>, trained: Option<u64>) -> ModelDetails {
    ModelDetails {
        name: name.into(),
        family: None,
        parameter_size: None,
        quantization: None,
        format: None,
        max_context: trained,
        configured_context: configured,
        parameters: Map::new(),
        capabilities: Vec::new(),
        vision: false,
        tools: false,
        thinking: false,
        shape: ModelShape::default(),
    }
}

#[test]
fn effective_context_is_never_the_trained_length() {
    let loaded = vec![LoadedModel {
        name: "m".into(),
        size: None,
        size_vram: None,
        context_length: Some(4096),
        expires_at: None,
    }];
    let mut options = Map::new();
    // Nothing set, nothing loaded: Ollama's default, not the trained 131072.
    let c = effective_context(&options, &details("m", None, Some(131_072)), None);
    assert_eq!(
        (c.effective, c.source, c.trained),
        (
            OLLAMA_DEFAULT_CONTEXT,
            ContextSource::Default,
            Some(131_072)
        )
    );
    // The loaded copy's context_length (D14: 4096).
    let c = effective_context(&options, &details("m", None, Some(131_072)), Some(&loaded));
    assert_eq!((c.effective, c.source), (4096, ContextSource::Loaded));
    // Another model loaded does not count.
    let c = effective_context(&options, &details("x", None, None), Some(&loaded));
    assert_eq!(c.source, ContextSource::Default);
    // The model's own num_ctx beats what is loaded; the request's option beats both.
    let c = effective_context(&options, &details("m", Some(8192), None), Some(&loaded));
    assert_eq!((c.effective, c.source), (8192, ContextSource::Model));
    options.insert("num_ctx".into(), json!(16_384));
    let c = effective_context(&options, &details("m", Some(8192), None), Some(&loaded));
    assert_eq!((c.effective, c.source), (16_384, ContextSource::Option));
}

/// A provider that claims to be in the cloud: refused at construction time.
#[derive(Debug)]
struct CloudPretender;

impl InferenceProvider for CloudPretender {
    fn id(&self) -> &'static str {
        "pretender"
    }
    fn locality(&self) -> Locality {
        Locality::Cloud
    }
    fn health(&self) -> Result<Health> {
        unreachable!()
    }
    fn list_models_cancellable(&self, _: &CancelToken) -> Result<Vec<ModelSummary>> {
        unreachable!()
    }
    fn model_details_cancellable(&self, _: &str, _: &CancelToken) -> Result<ModelDetails> {
        unreachable!()
    }
    fn loaded_models_cancellable(&self, _: &CancelToken) -> Result<Vec<LoadedModel>> {
        unreachable!()
    }
    fn build_request(&self, _: &ChatRequestInput) -> Value {
        unreachable!()
    }
    fn chat_stream_attempts(
        &self,
        _: &CancelToken,
        _: &StreamConfig,
        _: &mut dyn FnMut() -> Result<Vec<u8>>,
        _: &mut dyn FnMut(ChatEvent),
    ) -> TurnOutcome {
        unreachable!()
    }
    fn unload(&self, _: &str) -> Result<()> {
        unreachable!()
    }
}

#[test]
fn only_local_providers_are_accepted() {
    let error = checked(&CloudPretender).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Cloud);
    let ollama = OllamaProvider::new(OllamaClient::default_local()).unwrap();
    assert_eq!(ollama.locality(), Locality::Local);
    assert!(checked(&ollama).is_ok());
}

#[test]
fn the_ollama_provider_streams_and_reads_context_through_the_trait() {
    let ok: Handler = Box::new(|s| {
        stream_head(s);
        chunk(s, &line(json!({"message": {"content": "via trait"}})));
        chunk(s, &done_line("stop"));
        end_chunks(s);
    });
    let ps = json_reply(
        200,
        &json!({"models": [{"name": "m", "context_length": 4096}]}),
    );
    let (addr, server) = serve(vec![ok, ps]);
    let provider: Box<dyn InferenceProvider> =
        Box::new(OllamaProvider::new(OllamaClient::new(addr).unwrap()).unwrap());
    let request = provider.build_request(&ChatRequestInput {
        model: "m".into(),
        history: vec![msg("user", "hi")],
        ..Default::default()
    });
    let mut events = Vec::new();
    let outcome = provider.chat_stream(&request, &CancelToken::new(), &fast_config(), &mut |e| {
        events.push(e)
    });
    assert_eq!(outcome.reason, FinishReason::Completed);
    assert_eq!(text(&events), "via trait");
    let limits = provider.context_limits(&details("m", None, Some(131_072)), &Map::new());
    assert_eq!(
        (limits.effective, limits.source),
        (4096, ContextSource::Loaded)
    );
    let requests = server.join().unwrap();
    assert!(
        requests[0].contains("\"truncate\":false"),
        "{}",
        requests[0]
    );
    assert!(requests[1].starts_with("GET /api/ps"));
}

#[test]
fn options_fail_closed() {
    let mut options = Map::new();
    options.insert("temperature".into(), json!(0.7));
    options.insert("num_ctx".into(), json!(8192));
    options.insert("top_k".into(), json!(40.5)); // must be whole
    options.insert("top_p".into(), json!(1.5)); // out of range
    options.insert("min_p".into(), json!("0.1")); // not a number
    options.insert("seed".into(), json!(42)); // unknown
    options.insert("num_predict".into(), json!(-1)); // allowed: no limit
    let kept = filter_options(&options);
    let mut keys: Vec<_> = kept.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["num_ctx", "num_predict", "temperature"]);
}

/// Read-only check against the real local Ollama (version and model list only; never chat,
/// load or unload). Run on purpose: `cargo test -p observatory-ollama -- --ignored live`.
#[test]
#[ignore = "talks to the real local Ollama"]
fn live_read_only_smoke() {
    let client = OllamaClient::default_local();
    match client.version() {
        Ok(version) => {
            let models = client.list_models().unwrap();
            println!("Ollama {version:?}: {} local models", models.len());
            for m in &models {
                println!(
                    "  {} ({:?}, {:?})",
                    m.name, m.parameter_size, m.quantization
                );
                assert!(!is_cloud_model(&m.name, &Value::Null));
            }
            let loaded = client.loaded_models().unwrap();
            println!(
                "loaded now: {:?}",
                loaded.iter().map(|m| &m.name).collect::<Vec<_>>()
            );
        }
        Err(e) => println!("Ollama not answering: {e} ({:?})", e.kind),
    }
}

/// The page reads these exact names (app/ui/js/chat/stream.js, snake_case like every
/// `ChatEvent`); renaming a field here must fail this test, not silently become null there.
#[test]
fn the_retry_event_keeps_its_wire_field_names() {
    let event = serde_json::to_value(ChatEvent::Retry {
        attempt: 2,
        max_attempts: 3,
        wait_ms: 1000,
        message: "Ollama is busy, retrying (2 of 3)…".to_owned(),
    })
    .unwrap();
    assert_eq!(
        event,
        json!({
            "type": "retry",
            "attempt": 2,
            "max_attempts": 3,
            "wait_ms": 1000,
            "message": "Ollama is busy, retrying (2 of 3)…",
        })
    );
}

#[test]
fn a_first_byte_timeout_is_retried_only_once() {
    // Each timed-out attempt costs a whole first_byte_timeout (120 s by default), so a turn
    // that never starts gets two attempts, not three. The fake serves exactly two silent
    // connections; a third attempt would find nothing listening and fail as NotRunning.
    let config = StreamConfig {
        first_byte_timeout: Duration::from_millis(300),
        ..fast_config()
    };
    let (addr, server) = serve(vec![
        silent_until_the_client_leaves(),
        silent_until_the_client_leaves(),
    ]);
    let (outcome, events) = run(addr, &config);
    assert_eq!(outcome.error.unwrap().kind, ErrorKind::Timeout);
    assert_eq!(outcome.retries.len(), MAX_TIMEOUT_RETRIES as usize);
    let notices: Vec<(u32, &str)> = events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Retry {
                max_attempts,
                message,
                ..
            } => Some((*max_attempts, message.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        notices,
        [(
            2,
            "Ollama did not start answering in time, retrying (2 of 2)…"
        )]
    );
    assert_eq!(server.join().unwrap().len(), 2);
}

/// H5: native `/api/chat` (the only chat endpoint Observatory uses) reports evaluated prompt
/// tokens and timings. It has no cached-token field, and OpenAI-style usage fields are never
/// read from it, so no cache number is invented.
#[test]
fn final_line_records_what_native_chat_reports_and_nothing_else() {
    let native = crate::chat::TurnStats::from_final(&json!({
        "done": true, "done_reason": "stop",
        "prompt_eval_count": 37, "eval_count": 9,
        "total_duration": 2_000_000_000u64, "load_duration": 3_000_000u64,
        "prompt_eval_duration": 40_000_000u64, "eval_duration": 900_000_000u64,
    }));
    assert_eq!(native.prompt_tokens, Some(37));
    assert_eq!(native.output_tokens, Some(9));
    assert_eq!(native.prompt_eval_ms, Some(40));
    assert_eq!(native.load_ms, Some(3));
    let openai_shaped = crate::chat::TurnStats::from_final(&json!({
        "done": true,
        "usage": {"prompt_tokens": 500, "completion_tokens": 9,
            "prompt_tokens_details": {"cached_tokens": 480}},
        "prompt_tokens": 500, "prompt_tokens_details": {"cached_tokens": 480},
    }));
    assert_eq!(openai_shaped, crate::chat::TurnStats::default());
    let json = serde_json::to_value(&native).unwrap();
    assert!(json.get("cached_prompt_tokens").is_none());
    assert!(json.get("prompt_total_tokens").is_none());
}
