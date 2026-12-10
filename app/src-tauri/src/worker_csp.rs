//! A strict Content-Security-Policy for every web worker the page starts (review 03 F5, R7).
//!
//! Tauri adds the app's CSP (`tauri.conf.json`) only to HTML responses. A dedicated worker is
//! governed by the CSP of its own script's response, so the pdf.js worker
//! (`vendor/pdfjs/pdf.worker.min.mjs`) used to run with none: code running inside it (a hostile
//! PDF exploiting pdf.js) could `fetch()` any address or open a WebSocket.
//!
//! Tauri 2 calls a per-webview hook after building each app-asset response
//! (`on_web_resource_request`; `tauri-2.13.0/src/protocol/tauri.rs`, `get_response`). [`apply`]
//! gives every response that is NOT an HTML document [`WORKER_CSP`]. A CSP header on a script,
//! style sheet, image or data response is ignored unless that response becomes a worker (or a
//! document), so this changes nothing for the page's own modules but locks down every worker,
//! whatever path or spelling it was started from. HTML responses keep Tauri's CSP untouched.
//! The `preview` scheme has its own handler and CSP (`preview/bridge.rs`).
//!
//! The hook is set on a webview, so the main window is built here from its `tauri.conf.json`
//! entry (which says `"create": false`) instead of by Tauri at start-up.
//!
//! Proof in the real WebView2: the chat self-test starts `js/selftest-worker.js` (a probe
//! worker served by the same hook) and checks it cannot `eval`, build a `Function`, or reach
//! the canary port, then reads a real PDF through pdf.js's worker under this policy
//! (`diag/selftest_preview.rs`, `verify_worker_csp`).

use std::borrow::Cow;
use tauri::http::{HeaderValue, Request, Response, header};

/// The policy for workers: their own scripts and the app's files (pdf.js fetches its CMaps
/// itself), nothing else. No eval, no wasm, no nested workers, no network.
pub const WORKER_CSP: &str = "default-src 'none'; script-src 'self'; connect-src 'self'; \
     worker-src 'none'; base-uri 'none'; form-action 'none'";

/// Whether a response is an HTML document (those keep Tauri's own CSP).
fn is_html(response: &Response<Cow<'static, [u8]>>) -> bool {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| {
            let t = t.trim_start().to_ascii_lowercase();
            t.starts_with("text/html") || t.starts_with("application/xhtml+xml")
        })
}

/// The `on_web_resource_request` hook: every app response that is not an HTML document gets
/// [`WORKER_CSP`], replacing any CSP it had.
pub fn apply(_request: Request<Vec<u8>>, response: &mut Response<Cow<'static, [u8]>>) {
    if is_html(response) {
        return;
    }
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(WORKER_CSP),
    );
}

/// Builds the main window from its `tauri.conf.json` entry (`"create": false` there), with the
/// worker policy hook. Call once, first thing in `setup`.
pub fn create_main_window(app: &tauri::App) -> tauri::Result<()> {
    #[allow(unused_mut)]
    let mut config = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .cloned()
        .ok_or_else(|| tauri::Error::WindowNotFound)?;
    // S12a: on Windows the page draws the title bar and its window buttons (one top row);
    // Linux keeps its native title bar. The shadow, resize edges and snapping stay
    // (`window_frame.rs`).
    #[cfg(windows)]
    {
        config.decorations = false;
    }
    let _window = tauri::WebviewWindowBuilder::from_config(app.handle(), &config)?
        .on_web_resource_request(apply)
        .build()?;
    #[cfg(windows)]
    crate::window_frame::install(&_window);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn respond(content_type: Option<&str>, csp: Option<&str>) -> Response<Cow<'static, [u8]>> {
        let mut b = Response::builder();
        if let Some(t) = content_type {
            b = b.header(header::CONTENT_TYPE, t);
        }
        if let Some(c) = csp {
            b = b.header(header::CONTENT_SECURITY_POLICY, c);
        }
        b.body(Cow::Borrowed(&b"x"[..])).unwrap()
    }

    fn request(path: &str) -> Request<Vec<u8>> {
        Request::builder()
            .uri(format!("http://tauri.localhost{path}"))
            .body(Vec::new())
            .unwrap()
    }

    fn csp<'a>(r: &'a Response<Cow<'static, [u8]>>) -> Option<&'a str> {
        r.headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok())
    }

    #[test]
    fn the_pdf_worker_and_every_other_script_get_the_strict_policy() {
        for (path, kind) in [
            ("/vendor/pdfjs/pdf.worker.min.mjs", "text/javascript"),
            ("/vendor/pdfjs/pdf.worker.min.mjs?x=1", "text/javascript"),
            ("/vendor/pdfjs/PDF.WORKER.MIN.MJS", "application/javascript"),
            ("/js/selftest-worker.js", "text/javascript"),
            ("/js/chat/markdown.js", "text/javascript"),
            ("/vendor/pdfjs/cmaps/78-H.bcmap", "application/octet-stream"),
            ("/css/app.css", "text/css"),
            ("/unknown", "application/octet-stream"),
        ] {
            let mut r = respond(Some(kind), None);
            apply(request(path), &mut r);
            assert_eq!(csp(&r), Some(WORKER_CSP), "{path}");
        }
        // No content type at all is not treated as a document.
        let mut r = respond(None, None);
        apply(request("/x"), &mut r);
        assert_eq!(csp(&r), Some(WORKER_CSP));
        // A weaker CSP already on the response is replaced, not added to.
        let mut r = respond(Some("text/javascript"), Some("default-src *"));
        apply(request("/x.js"), &mut r);
        assert_eq!(
            r.headers()
                .get_all(header::CONTENT_SECURITY_POLICY)
                .iter()
                .count(),
            1
        );
        assert_eq!(csp(&r), Some(WORKER_CSP));
    }

    #[test]
    fn html_documents_keep_the_apps_own_policy() {
        let app_csp = "default-src 'none'; script-src 'self'";
        for kind in [
            "text/html",
            "text/html; charset=utf-8",
            "TEXT/HTML",
            "application/xhtml+xml",
        ] {
            let mut r = respond(Some(kind), Some(app_csp));
            apply(request("/index.html"), &mut r);
            assert_eq!(csp(&r), Some(app_csp), "{kind}");
        }
    }

    #[test]
    fn the_worker_policy_allows_no_eval_network_or_nested_workers() {
        for part in [
            "default-src 'none'",
            "script-src 'self'",
            "connect-src 'self'",
            "worker-src 'none'",
        ] {
            assert!(WORKER_CSP.contains(part), "{part}");
        }
        for bad in [
            "unsafe-eval",
            "wasm-unsafe-eval",
            "unsafe-inline",
            "blob:",
            "data:",
            "http:",
            "https:",
            "*",
        ] {
            assert!(!WORKER_CSP.contains(bad), "{bad}");
        }
    }

    #[test]
    fn the_main_window_is_built_here_with_the_hook() {
        // Tauri must not create the window itself, or it would have no hook.
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let windows = conf["app"]["windows"].as_array().unwrap();
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0]["label"], "main");
        assert_eq!(windows[0]["create"], false);
        let main = include_str!("main.rs");
        let setup = &main[main.find(".setup(").unwrap()..];
        assert!(
            setup[..setup.find("app.path()").unwrap()]
                .contains("worker_csp::create_main_window(app)"),
            "the window is built at the start of setup"
        );
    }
}
