//! Behaviour tests against a scripted server that speaks the OpenAI chat API, on 127.0.0.1.
//! The chunks have llama-server's shape (see the design note for where it was checked).

use crate::tests::{
    Handler, chunk, fast_config, finished_count, json_reply, serve, silent_until_the_client_leaves,
    text,
};
use crate::*;
use serde_json::{Map, Value, json};
use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

fn sse_head(s: &mut TcpStream) {
    s.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n",
    )
    .unwrap();
}

fn event(v: &Value) -> Vec<u8> {
    format!("data: {v}\n\n").into_bytes()
}

fn delta(delta: Value) -> Vec<u8> {
    event(&json!({"object": "chat.completion.chunk",
                  "choices": [{"index": 0, "delta": delta, "finish_reason": null}]}))
}

fn finish(reason: &str) -> Vec<u8> {
    event(&json!({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]}))
}

fn counts() -> Vec<u8> {
    event(&json!({
        "choices": [],
        "usage": {"prompt_tokens": 120, "completion_tokens": 40, "total_tokens": 160,
                  "prompt_tokens_details": {"cached_tokens": 100}},
        "timings": {"cache_n": 100, "prompt_n": 20, "prompt_ms": 50.4,
                    "predicted_n": 40, "predicted_ms": 800.0}
    }))
}

/// One whole streamed reply. The client leaves at `[DONE]` (or at an error), so what is written
/// after that may find nobody there.
fn reply(pieces: Vec<Vec<u8>>) -> Handler {
    Box::new(move |s| {
        sse_head(s);
        for piece in &pieces {
            let sent = write!(s, "{:x}\r\n", piece.len())
                .and_then(|()| s.write_all(piece))
                .and_then(|()| s.write_all(b"\r\n"));
            if sent.is_err() {
                return;
            }
        }
        let _ = s.write_all(b"0\r\n\r\n");
    })
}

const DONE: &[u8] = b"data: [DONE]\n\n";

fn provider(addr: SocketAddr) -> CompatibleProvider {
    CompatibleProvider::new(addr, COMPATIBLE_DEFAULT_CONTEXT).unwrap()
}

fn run_with(
    addr: SocketAddr,
    config: &StreamConfig,
    cancel: &CancelToken,
) -> (TurnOutcome, Vec<ChatEvent>) {
    let mut events = Vec::new();
    let body = json!({"model": "m", "messages": [{"role": "user", "content": "hi"}],
                      "stream": true, "truncate": false});
    let outcome = provider(addr).chat_stream(&body, cancel, config, &mut |e| events.push(e));
    (outcome, events)
}

fn run(addr: SocketAddr) -> (TurnOutcome, Vec<ChatEvent>) {
    run_with(addr, &fast_config(), &CancelToken::new())
}

fn calls(events: &[ChatEvent]) -> Vec<(String, Value)> {
    events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::ToolCall { name, arguments } => Some((name.clone(), arguments.clone())),
            _ => None,
        })
        .collect()
}

fn failure(outcome: &TurnOutcome) -> &OllamaError {
    outcome.error.as_ref().expect("the turn failed")
}

#[test]
fn a_reply_streams_with_its_thinking_counts_and_speed() {
    let (addr, server) = serve(vec![reply(vec![
        delta(json!({"role": "assistant", "content": null})),
        b": a comment\nevent: message\n".to_vec(),
        delta(json!({"reasoning_content": "Let me see. "})),
        delta(json!({"content": "Hel"})),
        delta(json!({"content": "lo \u{e9}"})),
        finish("stop"),
        counts(),
        DONE.to_vec(),
    ])]);
    let (outcome, events) = run(addr);
    assert_eq!(outcome.reason, FinishReason::Completed);
    assert_eq!(text(&events), "Hello \u{e9}");
    assert!(events.contains(&ChatEvent::ReasoningDelta {
        text: "Let me see. ".into()
    }));
    assert_eq!(finished_count(&events), 1);
    assert_eq!(events.first(), Some(&ChatEvent::TurnStarted));
    let stats = &outcome.stats;
    assert_eq!(stats.prompt_tokens, Some(120));
    assert_eq!(stats.cached_tokens, Some(100));
    assert_eq!(stats.output_tokens, Some(40));
    assert_eq!(stats.prompt_eval_ms, Some(50));
    assert_eq!(stats.eval_ms, Some(800));
    assert_eq!(stats.total_ms, Some(850));
    assert_eq!(stats.load_ms, None);
    assert_eq!(stats.decode_tokens_per_sec, Some(50.0));
    assert!(stats.time_to_first_token_ms.is_some());
    let request = server.join().unwrap().remove(0);
    assert!(
        request.starts_with("POST /v1/chat/completions "),
        "{request}"
    );
    assert!(!request.contains("truncate"), "{request}");
    assert!(
        !request.to_ascii_lowercase().contains("authorization"),
        "{request}"
    );
}

#[test]
fn an_event_split_anywhere_still_reads() {
    let whole = [
        delta(json!({"content": "caf\u{e9}"})),
        finish("stop"),
        DONE.to_vec(),
    ]
    .concat();
    let (addr, server) = serve(vec![reply(whole.chunks(1).map(<[u8]>::to_vec).collect())]);
    let (outcome, events) = run(addr);
    assert_eq!(outcome.reason, FinishReason::Completed);
    assert_eq!(text(&events), "caf\u{e9}");
    server.join().unwrap();
}

#[test]
fn counts_that_are_missing_stay_unknown() {
    let (addr, server) = serve(vec![
        reply(vec![
            delta(json!({"content": "x"})),
            finish("stop"),
            DONE.to_vec(),
        ]),
        // Zeroes after real text are a server that doesn't count.
        reply(vec![
            delta(json!({"content": "x"})),
            finish("stop"),
            event(&json!({"choices": [], "usage": {"prompt_tokens": 0, "completion_tokens": 0}})),
            DONE.to_vec(),
        ]),
    ]);
    for _ in 0..2 {
        let (outcome, _) = run(addr);
        assert_eq!(outcome.reason, FinishReason::Completed);
        let stats = &outcome.stats;
        assert_eq!(stats.prompt_tokens, None);
        assert_eq!(stats.output_tokens, None);
        assert_eq!(stats.cached_tokens, None);
        assert_eq!(stats.eval_ms, None);
        assert_eq!(stats.total_ms, None);
        assert_eq!(stats.decode_tokens_per_sec, None);
    }
    server.join().unwrap();
}

#[test]
fn timings_fill_in_for_missing_usage() {
    let (addr, server) = serve(vec![reply(vec![
        delta(json!({"content": "x"})),
        event(
            &json!({"choices": [{"delta": {}, "finish_reason": "length"}],
            "timings": {"cache_n": 7, "prompt_n": 5, "prompt_ms": 10, "predicted_n": 3,
                        "predicted_ms": 30}}),
        ),
        DONE.to_vec(),
    ])]);
    let (outcome, _) = run(addr);
    assert_eq!(outcome.reason, FinishReason::MaxTokens);
    assert_eq!(outcome.stats.prompt_tokens, Some(12));
    assert_eq!(outcome.stats.cached_tokens, Some(7));
    assert_eq!(outcome.stats.output_tokens, Some(3));
    server.join().unwrap();
}

#[test]
fn tool_calls_are_put_together_from_their_pieces() {
    let piece = |index: u64, function: Value| {
        delta(json!({"tool_calls": [{"index": index, "function": function}]}))
    };
    let (addr, server) = serve(vec![reply(vec![
        delta(
            json!({"tool_calls": [{"index": 0, "id": "a", "type": "function",
                     "function": {"name": "read_file", "arguments": ""}}]}),
        ),
        piece(0, json!({"arguments": "{\"path\":"})),
        delta(
            json!({"tool_calls": [{"index": 1, "id": "b", "type": "function",
                     "function": {"name": "now", "arguments": ""}}]}),
        ),
        piece(0, json!({"arguments": "\"a.txt\"}"})),
        delta(
            json!({"tool_calls": [{"index": 2, "id": "c", "type": "function",
                     "function": {"name": "broken", "arguments": "{\"x\":"}}]}),
        ),
        finish("tool_calls"),
        DONE.to_vec(),
    ])]);
    let (outcome, events) = run(addr);
    assert_eq!(outcome.reason, FinishReason::Completed);
    assert_eq!(
        calls(&events),
        [
            ("read_file".into(), json!({"path": "a.txt"})),
            ("now".into(), json!({})),
            // Not JSON: handed on as it is for the app's own check to answer.
            ("broken".into(), json!("{\"x\":")),
        ]
    );
    server.join().unwrap();
}

#[test]
fn tool_calls_without_an_index_are_told_apart_by_id() {
    let (addr, server) = serve(vec![reply(vec![
        delta(json!({"tool_calls": [
            {"id": "a", "function": {"name": "one", "arguments": "{}"}},
            {"id": "b", "function": {"name": "two", "arguments": {"n": 2}}}]})),
        finish("tool_calls"),
        DONE.to_vec(),
    ])]);
    let (_, events) = run(addr);
    assert_eq!(
        calls(&events),
        [("one".into(), json!({})), ("two".into(), json!({"n": 2}))]
    );
    server.join().unwrap();
}

#[test]
fn a_flood_of_tool_calls_is_stopped() {
    let many: Vec<Value> = (0..=MAX_TOOL_CALLS_PER_RESPONSE)
        .map(|i| json!({"index": i, "function": {"name": "t", "arguments": "{}"}}))
        .collect();
    let (addr, server) = serve(vec![reply(vec![delta(json!({ "tool_calls": many }))])]);
    let (outcome, events) = run(addr);
    assert_eq!(outcome.reason, FinishReason::Failed);
    assert!(failure(&outcome).message.contains("tool calls"));
    assert!(calls(&events).is_empty());
    server.join().unwrap();
}

#[test]
fn a_broken_stream_fails_plainly_and_runs_no_tool() {
    let half_call = delta(json!({"tool_calls": [{"index": 0,
        "function": {"name": "write_file", "arguments": "{}"}}]}));
    let (addr, server) = serve(vec![
        reply(vec![
            delta(json!({"content": "x"})),
            b"data: {oops\n\n".to_vec(),
        ]),
        reply(vec![half_call]),
        reply(vec![b"<html>hello</html>\n".to_vec()]),
        reply(vec![event(
            &json!({"error": {"code": 500, "message": "out of memory", "type": "server_error"}}),
        )]),
    ]);
    let (malformed, events) = run(addr);
    assert_eq!(failure(&malformed).kind, ErrorKind::Protocol);
    assert_eq!(text(&events), "x");
    assert_eq!(finished_count(&events), 1);
    let (cut_off, events) = run(addr);
    assert_eq!(failure(&cut_off).kind, ErrorKind::Protocol);
    assert!(calls(&events).is_empty());
    let (web_page, _) = run(addr);
    assert_eq!(failure(&web_page).kind, ErrorKind::Protocol);
    let (said, _) = run(addr);
    assert_eq!(failure(&said).message, "Your server said: out of memory");
    server.join().unwrap();
}

#[test]
fn a_whole_reply_from_a_server_that_does_not_stream_is_read() {
    let (addr, server) = serve(vec![json_reply(
        200,
        &json!({"object": "chat.completion",
            "choices": [{"message": {"role": "assistant", "content": "all at once"},
                         "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 3, "completion_tokens": 3}}),
    )]);
    let (outcome, events) = run(addr);
    assert_eq!(outcome.reason, FinishReason::Completed);
    assert_eq!(text(&events), "all at once");
    assert_eq!(outcome.stats.prompt_tokens, Some(3));
    server.join().unwrap();
}

#[test]
fn stop_ends_the_turn_and_a_silent_server_times_out() {
    let hang = || -> Handler {
        Box::new(|s| {
            sse_head(s);
            chunk(s, &delta(json!({"content": "x"})));
            silent_until_the_client_leaves()(s);
        })
    };
    let (addr, server) = serve(vec![hang(), hang()]);
    let cancel = CancelToken::new();
    let stopper = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        stopper.cancel();
    });
    let begun = Instant::now();
    let (stopped, events) = run_with(addr, &fast_config(), &cancel);
    assert_eq!(stopped.reason, FinishReason::Cancelled);
    assert_eq!(text(&events), "x");
    assert!(begun.elapsed() < Duration::from_secs(2));

    let config = StreamConfig {
        stall_timeout: Duration::from_millis(300),
        ..fast_config()
    };
    let (stalled, _) = run_with(addr, &config, &CancelToken::new());
    assert_eq!(failure(&stalled).kind, ErrorKind::Timeout);
    assert_eq!(
        failure(&stalled).message,
        "Your server took too long to answer"
    );
    assert!(stalled.retries.is_empty(), "never after the first byte");
    server.join().unwrap();
}

#[test]
fn a_finished_reply_is_not_lost_when_the_counts_never_come() {
    let (addr, server) = serve(vec![Box::new(|s| {
        sse_head(s);
        chunk(s, &delta(json!({"content": "whole"})));
        chunk(s, &finish("stop"));
        silent_until_the_client_leaves()(s);
    })]);
    let config = StreamConfig {
        stall_timeout: Duration::from_millis(300),
        ..fast_config()
    };
    let (outcome, events) = run_with(addr, &config, &CancelToken::new());
    assert_eq!(outcome.reason, FinishReason::Completed);
    assert_eq!(text(&events), "whole");
    assert_eq!(outcome.stats.output_tokens, None);
    server.join().unwrap();
}

#[test]
fn a_loading_server_is_retried_visibly() {
    let loading = || {
        json_reply(
            503,
            &json!({"error": {"code": 503, "message": "Loading model",
                              "type": "unavailable_error"}}),
        )
    };
    let ok = || {
        reply(vec![
            delta(json!({"content": "ready"})),
            finish("stop"),
            DONE.to_vec(),
        ])
    };
    let (addr, server) = serve(vec![loading(), ok(), loading(), loading(), loading()]);
    let (outcome, events) = run(addr);
    assert_eq!(outcome.reason, FinishReason::Completed);
    assert_eq!(outcome.sent_attempts, [1, 2]);
    assert!(events.iter().any(|e| matches!(e,
        ChatEvent::Retry { message, .. } if message == "Your server is busy, retrying (2 of 3)…")));
    let (outcome, _) = run(addr);
    assert_eq!(outcome.sent_attempts, [1, 2, 3]);
    assert!(failure(&outcome).message.contains("still loading"));
    server.join().unwrap();
}

#[test]
fn a_server_that_wants_a_key_says_so() {
    let locked = || {
        json_reply(
            401,
            &json!({"error": {"code": 401, "message": "Invalid API Key",
                              "type": "authentication_error"}}),
        )
    };
    let (addr, server) = serve(vec![locked(), locked()]);
    let (outcome, _) = run(addr);
    assert_eq!(failure(&outcome).kind, ErrorKind::NeedsKey);
    assert!(failure(&outcome).message.contains("needs a key"));
    assert!(outcome.retries.is_empty());
    let error = provider(addr).list_models().unwrap_err();
    assert_eq!(error.kind, ErrorKind::NeedsKey);
    server.join().unwrap();
}

#[test]
fn a_prompt_that_does_not_fit_gives_the_sizes_and_the_right_advice() {
    let (addr, server) = serve(vec![json_reply(
        400,
        &json!({"error": {"code": 400, "message": "the request exceeds the available context size",
                          "type": "exceed_context_size_error",
                          "n_prompt_tokens": 9000, "n_ctx": 4096}}),
    )]);
    let (outcome, _) = run(addr);
    let error = failure(&outcome);
    assert_eq!(
        error.kind,
        ErrorKind::ContextOverflow {
            needed: Some(9000),
            available: Some(4096)
        }
    );
    assert!(error.message.contains("9,000") && error.message.contains("4,096"));
    assert!(!error.message.contains("Ollama"), "{}", error.message);
    server.join().unwrap();
}

#[test]
fn nothing_listening_is_not_ollamas_fault() {
    let (addr, server) = serve(vec![]);
    server.join().unwrap();
    let (outcome, _) = run(addr);
    let error = failure(&outcome);
    assert_eq!(error.kind, ErrorKind::NotRunning);
    assert!(error.message.starts_with("Your server is not answering"));
    assert_eq!(outcome.delivery(), Delivery::NotSent);
}

#[test]
fn only_loopback_is_dialled_directly() {
    let error = CompatibleProvider::new("192.168.1.5:8080".parse().unwrap(), 4096).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotLoopback);
}

fn listed(entries: Value) -> Handler {
    json_reply(200, &json!({"object": "list", "data": entries}))
}

#[test]
fn models_are_listed_without_ollamas_cloud_names() {
    let (addr, server) = serve(vec![
        listed(json!([
            {"id": "zeta", "meta": {"n_params": 7_248_023_552u64, "size": 4_000}},
            {"id": "C:\\models\\alpha.gguf"},
            {"id": "gpt-oss:120b-cloud"},
            {"id": "my-cloud"},
            {"id": ""},
        ])),
        json_reply(404, &json!({"error": "not found"})),
        json_reply(200, &json!({"hello": "world"})),
    ]);
    let provider = provider(addr);
    let models = provider.list_models().unwrap();
    let names: Vec<_> = models.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["C:\\models\\alpha.gguf", "my-cloud", "zeta"]);
    assert_eq!(models[2].parameter_size.as_deref(), Some("7.2B"));
    for _ in 0..2 {
        let error = provider.list_models().unwrap_err();
        assert!(
            error.message.contains("does not offer the OpenAI chat API"),
            "{error}"
        );
    }
    server.join().unwrap();
}

fn props(template: &str, caps: Value) -> Value {
    json!({"build_info": "b1-abc", "chat_template": template, "chat_template_caps": caps,
           "default_generation_settings": {"n_ctx": 32768},
           "modalities": {"vision": true, "audio": false}, "model_ftype": "Q4_K_M"})
}

#[test]
fn llama_server_says_what_the_model_can_do() {
    let entry = || listed(json!([{"id": "a/b c", "meta": {"n_ctx_train": 131_072}}]));
    let (addr, server) = serve(vec![
        entry(),
        json_reply(
            200,
            &props(
                "{% if enable_thinking %}",
                json!({"supports_tools": true,
                       "reasoning_effort_levels": ["low", "medium", "high"]}),
            ),
        ),
        entry(),
        json_reply(200, &props("plain", json!({"supports_tools": false}))),
    ]);
    let provider = provider(addr);
    let details = provider.model_details("a/b c").unwrap();
    assert!(details.tools && details.vision && details.thinking);
    assert!(details.capabilities.iter().any(|c| c == "thinking_levels"));
    assert_eq!(details.quantization.as_deref(), Some("Q4_K_M"));
    let mut options = Map::new();
    options.insert("num_ctx".into(), json!(8192)); // Ollama's setting: it must not count here
    let limits = provider.context_limits(&details, &options);
    assert_eq!(
        (limits.effective, limits.source, limits.trained),
        (32768, ContextSource::Server, Some(131_072))
    );
    let details = provider.model_details("a/b c").unwrap();
    assert!(!details.tools && !details.thinking);
    let requests = server.join().unwrap();
    assert!(
        requests[1].starts_with("GET /props?model=a%2Fb%20c&autoload=false "),
        "{}",
        requests[1]
    );
}

#[test]
fn a_server_without_props_is_not_guessed_at() {
    let (addr, server) = serve(vec![
        listed(json!([{"id": "m"}])),
        json_reply(404, &json!({"detail": "Not Found"})),
        // Something else that happens to answer /props.
        listed(json!([{"id": "m", "context_length": 16384,
                       "architecture": {"input_modalities": ["text", "image"]}}])),
        json_reply(
            200,
            &json!({"chat_template": "enable_thinking", "status": "fine"}),
        ),
        listed(json!([])),
    ]);
    let provider = CompatibleProvider::new(addr, 10_000).unwrap();
    let details = provider.model_details("m").unwrap();
    assert!(details.tools && !details.vision && !details.thinking);
    let limits = provider.context_limits(&details, &Map::new());
    assert_eq!(
        (limits.effective, limits.source),
        (10_000, ContextSource::Setting)
    );
    let details = provider.model_details("m").unwrap();
    assert!(details.vision && !details.thinking);
    assert_eq!(
        provider.context_limits(&details, &Map::new()).effective,
        16384
    );
    let gone = provider.model_details("m").unwrap_err();
    assert_eq!(gone.kind, ErrorKind::Http(404));
    server.join().unwrap();
}

/// KoboldCpp's `/props` has llama-server's shape without `build_info`.
#[test]
fn a_context_size_any_server_reports_is_used() {
    let (addr, server) = serve(vec![
        listed(json!([{"id": "koboldcpp/m"}])),
        json_reply(
            200,
            &json!({"chat_template": "{% if enable_thinking %}", "n_ctx": 12288,
                    "default_generation_settings": {"n_ctx": 12288},
                    "modalities": {"vision": true, "audio": false}}),
        ),
        listed(json!([{"id": "vllm", "max_model_len": 24576}])),
        json_reply(404, &json!({"detail": "Not Found"})),
    ]);
    let provider = provider(addr);
    let details = provider.model_details("koboldcpp/m").unwrap();
    assert!(details.vision && details.thinking);
    assert_eq!(details.format, None, "not called llama-server's");
    let limits = provider.context_limits(&details, &Map::new());
    assert_eq!(
        (limits.effective, limits.source),
        (12288, ContextSource::Server)
    );
    let details = provider.model_details("vllm").unwrap();
    let limits = provider.context_limits(&details, &Map::new());
    assert_eq!(
        (limits.effective, limits.source),
        (24576, ContextSource::Server)
    );
    server.join().unwrap();
}

#[test]
fn an_untouched_default_context_counts_as_assumed_not_known() {
    let (addr, server) = serve(vec![
        listed(json!([{"id": "m"}])),
        json_reply(404, &json!({})),
    ]);
    let untouched = provider(addr);
    let details = untouched.model_details("m").unwrap();
    let source = |p: &CompatibleProvider| p.context_limits(&details, &Map::new()).source;
    assert_eq!(source(&untouched), ContextSource::Default);
    let chosen = CompatibleProvider::new(addr, 8192).unwrap();
    assert_eq!(source(&chosen), ContextSource::Setting);
    server.join().unwrap();
}

#[test]
fn a_template_with_levels_but_no_switch_offers_the_levels() {
    let some = |levels: Value| {
        let (addr, server) = serve(vec![
            listed(json!([{"id": "m"}])),
            json_reply(
                200,
                &props("plain", json!({"reasoning_effort_levels": levels})),
            ),
        ]);
        let details = provider(addr).model_details("m").unwrap();
        server.join().unwrap();
        (
            details.thinking,
            details.capabilities.iter().any(|c| c == "thinking_levels"),
        )
    };
    assert_eq!(some(json!(["low", "medium", "high"])), (true, true));
    assert_eq!(some(json!(["high"])), (false, false));
}

/// A server that writes the whole reply before it sends any of it, as KoboldCpp does with tools.
#[test]
fn a_server_may_be_quiet_for_longer_once_it_has_answered() {
    let config = StreamConfig {
        first_byte_timeout: Duration::from_millis(200),
        stall_timeout: Duration::from_millis(100),
        ..fast_config()
    };
    let (addr, server) = serve(vec![
        Box::new(|s| {
            sse_head(s);
            std::thread::sleep(Duration::from_millis(500));
            chunk(s, &delta(json!({"content": "late"})));
            chunk(s, &finish("stop"));
            chunk(s, DONE);
        }),
        Box::new(|s| {
            sse_head(s);
            silent_until_the_client_leaves()(s);
        }),
    ]);
    let (outcome, events) = run_with(addr, &config, &CancelToken::new());
    assert_eq!(outcome.reason, FinishReason::Completed);
    assert_eq!(text(&events), "late");

    let (outcome, _) = run_with(addr, &config, &CancelToken::new());
    let error = failure(&outcome);
    assert_eq!(error.kind, ErrorKind::Timeout);
    assert!(
        error
            .message
            .contains("accepted the request, then sent nothing"),
        "{error}"
    );
    assert!(outcome.retries.is_empty());
    server.join().unwrap();
}

#[test]
fn a_servers_own_error_words_are_shown_whatever_their_shape() {
    let plain = |status: u16, body: &'static str| -> Handler {
        Box::new(move |s| {
            write!(
                s,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        })
    };
    let said = |handler: Handler| {
        let (addr, server) = serve(vec![handler]);
        let (outcome, _) = run(addr);
        server.join().unwrap();
        failure(&outcome).message.clone()
    };
    let text = said(plain(400, "  Unknown model\n  'x'  "));
    assert!(text.contains("Unknown model 'x'"), "{text}");
    let html = said(plain(
        400,
        "<html><body><h1>Bad\nGateway</h1><p>proxy</p></body></html>",
    ));
    assert!(html.contains("Bad Gateway proxy"), "{html}");
    assert!(!html.contains('<'), "{html}");
    let list = said(json_reply(
        422,
        &json!({"detail": [
            {"loc": ["body", "messages", 0], "msg": "Field required", "input": "my secret"},
            {"loc": ["body", "top_p"], "msg": "Too big"}]}),
    ));
    assert!(
        list.contains("body.messages.0: Field required; body.top_p: Too big"),
        "{list}"
    );
    assert!(!list.contains("secret"), "what was sent is not repeated");
    let long: &'static str = Box::leak("word ".repeat(5_000).into_boxed_str());
    assert!(said(plain(400, long)).chars().count() < 1_000);
}

#[test]
fn a_reply_the_server_ends_with_an_error_failed_and_runs_no_tool() {
    let (addr, server) = serve(vec![reply(vec![
        delta(json!({"content": "half"})),
        delta(json!({"tool_calls": [{"index": 0, "id": "a",
                     "function": {"name": "one", "arguments": "{}"}}]})),
        finish("error"),
        DONE.to_vec(),
    ])]);
    let (outcome, events) = run(addr);
    assert_eq!(outcome.reason, FinishReason::Failed);
    assert!(failure(&outcome).message.contains("because of an error"));
    assert_eq!(text(&events), "half");
    assert!(calls(&events).is_empty());
    server.join().unwrap();
}

#[test]
fn small_departures_from_the_format_are_tolerated() {
    let whole = |id: &str, name: &str| {
        delta(json!({"tool_calls": [{"index": 0, "id": id,
                     "function": {"name": name, "arguments": "{}"}}]}))
    };
    let (addr, server) = serve(vec![reply(vec![
        event(&json!({"choices": [{"delta": {"content": "a"}, "finish_reason": ""}]})),
        // One event over several `data:` lines.
        b"data: {\"choices\": [{\"delta\":\ndata:  {\"content\": \"b\"},\n".to_vec(),
        b"data: \"finish_reason\": null}]}\n\n".to_vec(),
        // Two whole calls that share an index.
        whole("x", "one"),
        whole("y", "two"),
        finish("tool_calls"),
        DONE.to_vec(),
    ])]);
    let (outcome, events) = run(addr);
    assert_eq!(outcome.reason, FinishReason::Completed);
    assert_eq!(outcome.stats.done_reason.as_deref(), Some("tool_calls"));
    assert_eq!(text(&events), "ab");
    assert_eq!(
        calls(&events),
        [("one".into(), json!({})), ("two".into(), json!({}))]
    );
    server.join().unwrap();

    // The same id again is still the same call.
    let piece = |name: &str, arguments: &str| {
        delta(json!({"tool_calls": [{"index": 0, "id": "x",
                     "function": {"name": name, "arguments": arguments}}]}))
    };
    let (addr, server) = serve(vec![reply(vec![
        piece("one", "{\"n\":"),
        piece("", "1}"),
        finish("tool_calls"),
        DONE.to_vec(),
    ])]);
    assert_eq!(calls(&run(addr).1), [("one".into(), json!({"n": 1}))]);
    server.join().unwrap();
}

#[test]
fn what_it_does_not_manage_is_refused_not_pretended() {
    let provider = provider("127.0.0.1:9".parse().unwrap());
    for error in [
        provider.unload("m").unwrap_err(),
        provider.loaded_models().unwrap_err(),
    ] {
        assert_eq!(error.kind, ErrorKind::NotSupported);
        assert!(error.message.contains("doesn't manage"), "{error}");
    }
}

#[test]
fn the_body_is_translated_and_ollamas_own_settings_stay_behind() {
    let neutral = json!({
        "model": "m",
        "messages": [
            {"role": "system", "content": "s"},
            {"role": "user", "content": "look", "images": ["/9j/AA", "iVBORAA", "<image: 3 KiB>"]},
            {"role": "assistant", "content": "", "tool_calls": [
                {"function": {"name": "read", "arguments": {"path": "a"}}},
                {"function": {"name": "read", "arguments": {"path": "b"}}},
                {"function": {"name": "now", "arguments": {}}}]},
            {"role": "tool", "tool_name": "read", "content": "A"},
            {"role": "tool", "tool_name": "now", "content": "noon"},
            {"role": "tool", "tool_name": "read", "content": "B"},
        ],
        "stream": true, "truncate": false, "think": "high",
        "tools": [{"type": "function", "function": {"name": "read"}}],
        "options": {"num_ctx": 8192, "num_predict": 100, "temperature": 0.5, "top_k": 40},
    });
    let body = compatible_wire(&neutral);
    assert_eq!(
        body,
        json!({
            "model": "m",
            "messages": [
                {"role": "system", "content": "s"},
                {"role": "user", "content": [
                    {"type": "text", "text": "look"},
                    {"type": "image_url", "image_url": {"url": "data:image/jpeg;base64,/9j/AA"}},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,iVBORAA"}},
                    {"type": "image_url", "image_url": {"url": "<image: 3 KiB>"}}]},
                {"role": "assistant", "content": "", "tool_calls": [
                    {"id": "call_1", "type": "function",
                     "function": {"name": "read", "arguments": "{\"path\":\"a\"}"}},
                    {"id": "call_2", "type": "function",
                     "function": {"name": "read", "arguments": "{\"path\":\"b\"}"}},
                    {"id": "call_3", "type": "function",
                     "function": {"name": "now", "arguments": "{}"}}]},
                {"role": "tool", "tool_call_id": "call_1", "content": "A"},
                {"role": "tool", "tool_call_id": "call_3", "content": "noon"},
                {"role": "tool", "tool_call_id": "call_2", "content": "B"},
            ],
            "stream": true, "stream_options": {"include_usage": true},
            "tools": [{"type": "function", "function": {"name": "read"}}],
            "chat_template_kwargs": {"enable_thinking": true}, "reasoning_effort": "high",
            "max_tokens": 100, "temperature": 0.5, "top_k": 40,
        })
    );
    let quiet = compatible_wire(&json!({"model": "m", "messages": [], "think": false,
                                        "options": {"num_predict": -1}}));
    assert_eq!(
        quiet["chat_template_kwargs"],
        json!({"enable_thinking": false})
    );
    assert!(quiet.get("max_tokens").is_none() && quiet.get("reasoning_effort").is_none());
}

/// An answer in a set form must be asked for in this API's words, or it would silently not be.
#[test]
fn a_form_for_the_answer_is_translated() {
    let schema = json!({"type": "object", "properties": {"name": {"type": "string"}}});
    let body = compatible_wire(&json!({"model": "m", "messages": [], "format": schema}));
    assert_eq!(body["response_format"]["type"], "json_schema");
    assert_eq!(body["response_format"]["json_schema"]["schema"], schema);
    assert!(body.get("format").is_none());
    let body = compatible_wire(&json!({"model": "m", "messages": [], "format": "json"}));
    assert_eq!(body["response_format"], json!({"type": "json_object"}));
    let body = compatible_wire(&json!({"model": "m", "messages": []}));
    assert!(body.get("response_format").is_none());
}

/// Lean: this stage must not change a byte of what Ollama receives.
#[test]
fn ollamas_body_goes_out_byte_for_byte() {
    let ollama = OllamaProvider::new(OllamaClient::default_local()).unwrap();
    let mut options = Map::new();
    options.insert("num_ctx".into(), json!(8192));
    let body = ollama.build_request(&ChatRequestInput {
        model: "m:7b".into(),
        history: vec![HistoryMessage {
            role: "user".into(),
            content: "hi".into(),
            images: vec!["iVBORAA".into()],
        }],
        think: true,
        supports_thinking: true,
        options,
        tools: vec![json!({"type": "function", "function": {"name": "now"}})],
        ..Default::default()
    });
    let expected = concat!(
        r#"{"messages":[{"content":"hi","images":["iVBORAA"],"role":"user"}],"model":"m:7b","#,
        r#""options":{"num_ctx":8192},"stream":true,"think":true,"#,
        r#""tools":[{"function":{"name":"now"},"type":"function"}],"truncate":false}"#
    );
    let sent = String::from_utf8(ollama.wire_bytes(&body)).unwrap();
    assert_eq!(serde_json::from_str::<Value>(expected).unwrap(), body);
    assert_eq!(sent, serde_json::to_string(&body).unwrap());
    assert_eq!(sent.len(), expected.len());
}

#[test]
fn a_servers_numbers_and_lists_have_limits() {
    let huge: Vec<Value> = (0..1_500)
        .map(|n| {
            json!({"id": format!("model-{n:04}"),
                        "meta": {"size": u64::MAX, "n_params": u64::MAX, "n_ctx": u64::MAX}})
        })
        .collect();
    let (addr, _) = serve(vec![listed(json!(huge))]);
    let models = provider(addr).list_models().unwrap();
    assert_eq!(models.len(), 1_000);
    assert_eq!(models[999].name, "model-0999", "the server's own order");
    assert!(models[0].size.is_none() && models[0].parameter_size.is_none());

    // Counts no request could have are "not given", never added to a total.
    let (addr, _) = serve(vec![reply(vec![
        delta(json!({"content": "hi"})),
        finish("stop"),
        event(&json!({"choices": [],
            "usage": {"prompt_tokens": u64::MAX, "completion_tokens": u64::MAX,
                      "prompt_tokens_details": {"cached_tokens": u64::MAX}}})),
        DONE.to_vec(),
    ])]);
    let stats = run(addr).0.stats;
    assert_eq!(
        (
            stats.prompt_tokens,
            stats.output_tokens,
            stats.cached_tokens
        ),
        (None, None, None)
    );
    let ollama = TurnStats::from_final(&json!({"eval_count": u64::MAX, "eval_duration": 1,
                                               "prompt_eval_count": 12}));
    assert_eq!(
        (ollama.prompt_tokens, ollama.output_tokens),
        (Some(12), None)
    );
    assert!(ollama.decode_tokens_per_sec.is_none());
}
