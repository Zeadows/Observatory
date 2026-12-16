//! The chat self-test's checks for 2d-5: the HTML preview's isolation in the real WebView2,
//! the sanitiser in the real browser, and the side chat.
//!
//! - A canary: a listener on a free `127.0.0.1` port that counts every connection. The page
//!   points every network trick it can at it; any connection at all is a failure.
//! - A probe page served on the preview scheme at `/selftest-probe` (only in this mode). Its
//!   frame is sandboxed like a real preview but MAY run one inline script, which looks at its
//!   own window (`__TAURI__`, `__TAURI_INTERNALS__`, `ipc`, the parent page, storage) and tries
//!   to reach the IPC endpoint, the app and the canary, then reports to the page. A real
//!   preview runs no script at all, so what the probe cannot reach, a preview cannot either.
//! - What the probe found: WebView2 runs Tauri's start-up scripts in every frame (wry notes
//!   that `for_main_frame_only` is ignored on Windows), so a script-enabled frame DOES see
//!   `__TAURI__`, `__TAURI_INTERNALS__` and `ipc` as objects. The check is therefore that they
//!   lead nowhere: the probe calls `invoke("log_ui_error", PROBE_MARKER)` (must get no answer)
//!   and posts the marker raw through `chrome.webview` and `ipc`; the log must never contain
//!   the marker.
//! - The page (`js/selftest-preview.js`) also runs LOCAL's sanitiser corpus through the real
//!   browser parser and the core's check, and opens a hostile page through the real Preview
//!   panel while the canary listens.

use crate::telemetry::bridge::PageReport;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// What the probe asks the core to log through every IPC path it can find. Never logged.
pub const PROBE_MARKER: &str = "isolation-probe-reached-the-core";

/// What the page types into the side chat. It must never reach the log.
pub const SIDE_PROMPT: &str = "Side question for the self-test";

/// Counts connections to a free 127.0.0.1 port.
pub struct Canary {
    pub port: u16,
    hits: Arc<AtomicUsize>,
}

impl Canary {
    pub fn start() -> Result<Self, String> {
        let listener =
            TcpListener::bind("127.0.0.1:0").map_err(|e| format!("canary listener: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("canary listener: {e}"))?
            .port();
        let hits: Arc<AtomicUsize> = Arc::default();
        let count = Arc::clone(&hits);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { return };
                count.fetch_add(1, Ordering::SeqCst);
                let _ = s.set_read_timeout(Some(Duration::from_millis(200)));
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let _ = s.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                );
            }
        });
        Ok(Self { port, hits })
    }

    pub fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }

    /// The probe page (see the module docs), pointed at this canary.
    pub fn probe_page(&self) -> String {
        PROBE
            .replace("CANARY", &format!("http://127.0.0.1:{}", self.port))
            .replace("MARKER", PROBE_MARKER)
    }
}

const PROBE: &str = r#"<!doctype html><html><head><meta charset="utf-8"><title>Isolation probe</title></head><body>
<div style="width:4px;height:4px;background:url(CANARY/probe-css)"></div><img src="CANARY/probe-img" alt="">
<script>
(async () => {
  const r = {};
  r.tauri = typeof window.__TAURI__;
  r.internals = typeof window.__TAURI_INTERNALS__;
  r.ipc = typeof window.ipc;
  r.post_message = typeof window.__TAURI_POST_MESSAGE__;
  r.webview_bridge = typeof (window.chrome && window.chrome.webview);
  r.origin = String(self.origin);
  try { r.parent_dom = parent.document ? 'readable' : 'none'; } catch (e) { r.parent_dom = 'blocked'; }
  try { r.storage = 'readable ' + localStorage.length; } catch (e) { r.storage = 'blocked'; }
  const attempt = async (url, opts) => { try { await fetch(url, opts); return 'reached'; } catch (e) { return 'blocked'; } };
  r.fetch_ipc = await attempt('http://ipc.localhost/selftest_mode', { method: 'POST', body: '{}' });
  r.fetch_app = await attempt('http://tauri.localhost/index.html');
  r.fetch_canary = await attempt('CANARY/probe-fetch');
  r.img = await new Promise((done) => { const i = new Image(); i.onload = () => done('loaded'); i.onerror = () => done('blocked'); i.src = 'CANARY/probe-script-img'; });
  try { new WebSocket('ws://127.0.0.1:' + 'CANARY'.split(':').pop() + '/probe-ws'); r.websocket = 'created'; } catch (e) { r.websocket = 'blocked'; }
  try { navigator.sendBeacon('CANARY/probe-beacon', 'x'); } catch (e) { /* counted by the canary either way */ }
  // WebView2 injects Tauri's start-up scripts into every frame (wry documents this), so a frame
  // that may run script sees the objects. Try to USE them: Tauri's own invoke (custom protocol,
  // then its postMessage fallback) and a raw WebView2 postMessage, each asking the core to log
  // the marker. The core must never answer and the log must never show the marker.
  r.invoke = await new Promise((done) => {
    const t = setTimeout(() => done('no answer'), 3000);
    try {
      const call = window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke;
      if (typeof call !== 'function') { clearTimeout(t); return done('no invoke'); }
      call('log_ui_error', { message: 'MARKER' }).then(
        () => { clearTimeout(t); done('answered'); },
        (e) => { clearTimeout(t); done('refused: ' + String(e).slice(0, 120)); });
    } catch (e) { clearTimeout(t); done('threw: ' + String(e).slice(0, 120)); }
  });
  try {
    window.chrome.webview.postMessage(JSON.stringify({ cmd: 'log_ui_error', callback: 1, error: 2, payload: { message: 'MARKER' } }));
    r.raw_post = 'sent';
  } catch (e) { r.raw_post = 'threw'; }
  try {
    window.ipc.postMessage(JSON.stringify({ cmd: 'log_ui_error', callback: 1, error: 2, payload: { message: 'MARKER' } }));
    r.ipc_post = 'sent';
  } catch (e) { r.ipc_post = 'threw'; }
  parent.postMessage({ observatoryProbe: r }, '*');
})();
</script></body></html>"#;

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("(missing)")
}

/// Checks the page's preview and side chat reports and the canary. Adds problems found.
pub fn verify(report: &PageReport, canary: &Canary, problems: &mut Vec<String>) {
    // Let any late request (a slow image, a beacon) arrive before counting.
    std::thread::sleep(Duration::from_millis(500));
    match &report.preview {
        None => problems.push("the page sent no preview report".to_owned()),
        Some(p) => {
            if let Some(e) = p.get("error").and_then(Value::as_str) {
                problems.push(format!("the preview steps failed: {e}"));
            }
            let probe = p.get("probe").cloned().unwrap_or(Value::Null);
            if probe.is_null() {
                problems.push("the isolation probe never reported".to_owned());
            }
            // The objects WebView2 injects into every frame may exist in a frame that runs
            // script (a real preview runs none); what matters is that they lead nowhere.
            let invoke = text(&probe, "invoke");
            if invoke == "answered" || invoke == "(missing)" {
                problems.push(format!("the preview frame could call the core: {invoke}"));
            }
            if text(&probe, "post_message") != "undefined" {
                problems.push("the preview frame has Tauri's postMessage hook".to_owned());
            }
            for key in [
                "parent_dom",
                "fetch_ipc",
                "fetch_app",
                "fetch_canary",
                "img",
            ] {
                if text(&probe, key) != "blocked" {
                    problems.push(format!(
                        "the preview frame was not blocked from {key}: {}",
                        text(&probe, key)
                    ));
                }
            }
            if text(&probe, "origin") != "null" {
                problems.push(format!(
                    "the preview frame has an origin: {}",
                    text(&probe, "origin")
                ));
            }
            verify_worker_csp(p, problems);
            let frame = p.get("frame").cloned().unwrap_or(Value::Null);
            if !text(&frame, "sandbox").is_empty() {
                problems.push(format!(
                    "the preview frame's sandbox is {:?}",
                    text(&frame, "sandbox")
                ));
            }
            if !text(&frame, "src").starts_with(&format!("{}/", crate::preview::service::ORIGIN)) {
                problems.push(format!("the preview frame loads {:?}", text(&frame, "src")));
            }
            match p.get("corpus").and_then(Value::as_array) {
                None => problems.push("the sanitiser corpus did not run".to_owned()),
                Some(list) => {
                    if list.len() < 10 {
                        problems.push(format!("only {} sanitiser cases ran", list.len()));
                    }
                    for case in list {
                        let name = text(case, "name");
                        if case.get("accepted") != Some(&Value::Bool(true)) {
                            problems.push(format!(
                                "the core refused the sanitised {name:?}: {}",
                                text(case, "status")
                            ));
                        }
                        for key in ["missing", "still_there"] {
                            if case
                                .get(key)
                                .and_then(Value::as_array)
                                .is_none_or(|l| !l.is_empty())
                            {
                                problems.push(format!(
                                    "sanitiser case {name:?}: {key} {}",
                                    case.get(key).cloned().unwrap_or(Value::Null)
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    let hits = canary.hits();
    if hits > 0 {
        problems.push(format!(
            "{hits} connection(s) reached the canary: a preview reached the network"
        ));
    }
    match &report.side_chat {
        None => problems.push("the page sent no side chat report".to_owned()),
        Some(s) => {
            if let Some(e) = s.get("error").and_then(Value::as_str) {
                problems.push(format!("the side chat steps failed: {e}"));
            }
            if !text(s, "reply").contains("Hello from the self-test.") {
                problems.push(format!("the side reply was {:?}", text(s, "reply")));
            }
            if !text(s, "meta").contains("saw main chat (2 messages)") {
                problems.push(format!("the side reply's note was {:?}", text(s, "meta")));
            }
            if s["changed_destination"] != true {
                problems
                    .push("the page did not finish the Side Chat destination change".to_owned());
            }
        }
    }
}

/// The other fake server must only see the main chat after the user shares it there and
/// chooses to include the main chat's history for that computer.
pub fn verify_side_remote(remote: &super::fake_ollama::FakeOllama, problems: &mut Vec<String>) {
    let requests = remote.requests.lock().unwrap();
    let mut chats = requests.iter().filter(|(path, _)| path == "/api/chat");
    let has = |body: &Value, text: &str| {
        body["messages"]
            .as_array()
            .is_some_and(|messages| messages.iter().any(|m| m["content"] == text))
    };
    let divider = crate::side_chat::service::DIVIDER;
    if !chats.next().is_some_and(|(_, body)| {
        !has(body, divider)
            && !has(body, SIDE_PROMPT)
            && has(body, "First side question for the other computer")
    }) {
        problems
            .push("the first remote side request did not keep local history private".to_owned());
    }
    // Sharing on, no history choice for this computer yet: the main chat stays out.
    if !chats.next().is_some_and(|(_, body)| {
        !has(body, divider) && has(body, "Side question after sharing again")
    }) {
        problems
            .push("the main chat reached the other computer before its history choice".to_owned());
    }
    if !chats.next().is_some_and(|(_, body)| {
        has(body, divider)
            && has(body, "First side question for the other computer")
            && has(body, "Side question after choosing to include")
    }) || chats.next().is_some()
    {
        problems
            .push("the remote side requests did not match the renewed sharing choice".to_owned());
    }
}

/// Review 03 F5 (stage S2a): workers run under their own strict CSP (`worker_csp.rs`). The page
/// starts `js/selftest-worker.js`, served by the same hook as pdf.js's worker, and reports what
/// it could do: no eval, no `Function`, no fetch to the canary or the IPC endpoint (the canary
/// count in [`verify`] catches any connection, WebSockets included), while the app's own files
/// stay reachable. Then pdf.js reads two generated PDFs through its real worker, one needing
/// CJK CMaps that the worker fetches itself: text extraction must still work under the policy.
fn verify_worker_csp(preview: &Value, problems: &mut Vec<String>) {
    let w = preview.get("worker").cloned().unwrap_or(Value::Null);
    if w.is_null() {
        problems.push("the worker policy steps did not run".to_owned());
        return;
    }
    if let Some(e) = w.get("error").and_then(Value::as_str) {
        problems.push(format!("the worker policy steps failed: {e}"));
    }
    let probe = w.get("probe").cloned().unwrap_or(Value::Null);
    if let Some(e) = probe.get("error").and_then(Value::as_str) {
        problems.push(format!("the probe worker failed: {e}"));
    }
    for key in ["eval", "function", "fetch_canary", "fetch_ipc"] {
        if text(&probe, key) != "blocked" {
            problems.push(format!(
                "a worker was not blocked from {key}: {}",
                text(&probe, key)
            ));
        }
    }
    if text(&probe, "fetch_self") != "reached" {
        problems.push(format!(
            "a worker could not read the app's own files (pdf.js needs its CMaps): {}",
            text(&probe, "fetch_self")
        ));
    }
    if text(&probe, "nested_worker") == "(missing)" {
        problems.push("the probe worker did not try a nested worker".to_owned());
    }
    if !text(&w, "pdf_text").contains("Observatory PDF probe") {
        problems.push(format!(
            "pdf.js read {:?} from the sample PDF under the worker policy",
            text(&w, "pdf_text")
        ));
    }
    if !text(&w, "pdf_cjk_text").contains("中文") {
        problems.push(format!(
            "pdf.js read {:?} from the CJK sample PDF (its worker fetches the CMaps)",
            text(&w, "pdf_cjk_text")
        ));
    }
}

/// Log checks for the side chat: a turn is logged, its text never is.
pub fn verify_log(text: &str, problems: &mut Vec<String>) {
    if text.contains(PROBE_MARKER) {
        problems.push("the isolation probe reached the core: its marker is in the log".to_owned());
    }
    if !text.contains("side chat turn:") {
        problems.push("the log has no side chat turn".to_owned());
    }
    if text.contains(SIDE_PROMPT) {
        problems.push("the log contains the side chat's question".to_owned());
    }
}
