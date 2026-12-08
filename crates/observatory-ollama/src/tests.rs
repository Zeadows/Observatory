//! Behaviour tests against a scripted fake Ollama on 127.0.0.1 (a random free port).

use crate::*;
use serde_json::{Map, Value, json};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

type Handler = Box<dyn FnOnce(&mut TcpStream) + Send>;

/// Serves one connection per handler, in order, then stops listening. Each handler runs after
/// the full request was read; the join handle returns the raw requests.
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

fn json_reply(status: u16, body: &Value) -> Handler {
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

fn chunk(s: &mut TcpStream, data: &[u8]) {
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

fn fast_config() -> StreamConfig {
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

fn finished_count(events: &[ChatEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, ChatEvent::TurnFinished { .. }))
        .count()
}

fn text(events: &[ChatEvent]) -> String {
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
fn nothing_listening_fails_at_once_without_retry() {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let started = Instant::now();
    let (outcome, _) = run(port, &StreamConfig::default());
    let error = outcome.error.unwrap();
    assert_eq!(error.kind, ErrorKind::NotRunning);
    assert_eq!(error.message, "Ollama is not running");
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn retry_delays_grow_and_are_capped() {
    let p = RetryPolicy::default();
    assert_eq!(p.delay_after(1), Duration::from_secs(2));
    assert_eq!(p.delay_after(2), Duration::from_secs(3));
    assert_eq!(p.delay_after(3), Duration::from_millis(4500));
    assert_eq!(p.delay_after(9), Duration::from_secs(15));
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
        }
    );
    let request = &server.join().unwrap()[0];
    assert!(request.ends_with(r#"{"model":"gemma3:4b"}"#), "{request}");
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
