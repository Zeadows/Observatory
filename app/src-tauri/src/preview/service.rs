//! HTML preview, core side: LOCAL's `server/preview/store.js` and `routes/preview.js`.
//!
//! A preview is HTML the model wrote, already reduced by the page's sanitiser
//! (`js/chat/preview-sanitize.js`) and checked again here ([`crate::preview::check`]). It is
//! kept in memory only, for a short time, and served to a fully sandboxed frame through the
//! app's own `preview` URI scheme (`http://preview.localhost/<id>` in WebView2), which is a
//! different origin from the app (`http://tauri.localhost`).
//!
//! Why a scheme of its own and not `srcdoc`: a `srcdoc` frame inherits the app page's policy,
//! whose `style-src 'self'` would block the page's own CSS (the point of a preview), and the
//! app's policy must not be loosened for it. A separate origin gets its own strict policy
//! ([`preview_csp`]) in its own response, exactly as LOCAL's `/preview/<id>` does, and the
//! app's policy gains only `frame-src http://preview.localhost`.
//!
//! What keeps a preview away from the app (each on its own is enough to stop scripts):
//! - the frame has `sandbox=""` (no scripts, opaque origin, no forms, pop-ups, navigation of
//!   the app, downloads or modals); the response repeats `sandbox` in its own policy;
//! - the policy allows no scripts and nothing from any address (`default-src 'none'`, only
//!   inline CSS and `data:` pictures and fonts), and only the app page may frame it;
//! - the frame is another, opaque origin, so it cannot read the app's page or storage, and
//!   its policy blocks the IPC endpoint (`connect-src` is `'none'`);
//! - the page never listens for messages from the frame.
//!
//! One thing that is NOT true, found by the self-test: on Windows, WebView2 runs Tauri's
//! start-up scripts in every frame (wry documents that `for_main_frame_only` is ignored there),
//! so a frame that is allowed to run script does see `window.__TAURI__`,
//! `__TAURI_INTERNALS__` and `window.ipc`. A real preview runs no script at all (above), so
//! nothing can touch them. The self-test checks that from inside a frame that MAY run script
//! (`diag/selftest_preview.rs`): Tauri's own `invoke` and raw WebView2 `postMessage` calls get no
//! answer and never reach a command, the parent page and storage are out of reach, the origin
//! is opaque, and no request reaches a local listener.

use crate::preview::check::check_preview_html;
use observatory_chats::new_chat_id;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// LOCAL's `MAX_PREVIEW_CHARS`: one preview (UTF-16 units, as JavaScript counts).
pub const MAX_PREVIEW_CHARS: usize = 512 * 1024;
/// LOCAL's `MAX_PREVIEWS`: kept at once; the oldest goes first.
pub const MAX_PREVIEWS: usize = 20;
/// LOCAL's `PREVIEW_TTL_MS`: 30 minutes.
pub const PREVIEW_TTL: Duration = Duration::from_secs(30 * 60);
/// LOCAL's `MAX_CREATES_PER_MINUTE`.
pub const MAX_CREATES_PER_MINUTE: usize = 30;

/// The scheme the previews are served on, and its address as the webview shows it: WebView2
/// spells a custom scheme `http://<scheme>.localhost`, WebKitGTK (S9, Linux) `<scheme>://localhost`.
pub const SCHEME: &str = "preview";
pub const ORIGIN: &str = if cfg!(target_os = "linux") {
    "preview://localhost"
} else {
    "http://preview.localhost"
};

/// The app's own policy (`tauri.conf.json`, written with WebView2's spelling) with the preview
/// frame source in this webview's spelling. Unchanged on Windows; on Linux (S9) only the
/// `frame-src` source changes, so the app may still frame nothing but previews.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn app_csp_for_this_webview(csp: &str) -> String {
    csp.replace(
        "frame-src http://preview.localhost",
        &format!("frame-src {ORIGIN}"),
    )
}
/// The app page's own origins (WebView2, then other platforms): the only ones that may frame
/// a preview.
pub const APP_ORIGINS: &str = "http://tauri.localhost tauri://localhost";

/// `^[a-f0-9]{32}$`
pub fn is_preview_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A new id: 32 lowercase hex characters (two of the chat store's random ids). Previews are
/// reachable only from this app's own WebView, and the content is not secret; the id only
/// has to be hard to guess and never repeat.
fn new_preview_id() -> String {
    let (a, b) = (new_chat_id(), new_chat_id());
    format!("{a}{}", &b[..8])
}

/// `preview_create`'s answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Created {
    pub id: String,
    pub url: String,
}

struct Item {
    id: String,
    html: String,
    at: Instant,
}

#[derive(Default)]
struct Inner {
    items: VecDeque<Item>,
    creates: VecDeque<Instant>,
}

/// Previews in memory. Nothing is ever written to disk.
pub struct PreviewStore {
    inner: Mutex<Inner>,
    now: Box<dyn Fn() -> Instant + Send + Sync>,
}

impl Default for PreviewStore {
    fn default() -> Self {
        Self::with_clock(Instant::now)
    }
}

impl PreviewStore {
    /// A store with its own clock (tests move time forward).
    pub fn with_clock(now: impl Fn() -> Instant + Send + Sync + 'static) -> Self {
        Self {
            inner: Mutex::default(),
            now: Box::new(now),
        }
    }

    fn sweep(&self, inner: &mut Inner) {
        let t = (self.now)();
        inner
            .items
            .retain(|i| t.saturating_duration_since(i.at) <= PREVIEW_TTL);
        inner
            .creates
            .retain(|c| t.saturating_duration_since(*c) < Duration::from_secs(60));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stores one page (LOCAL's `create`, after its route's format check). Errors are LOCAL's
    /// wording.
    pub fn create(&self, html: &str) -> Result<Created, String> {
        if html.trim().is_empty() {
            return Err("Nothing to preview".to_owned());
        }
        if html.encode_utf16().count() > MAX_PREVIEW_CHARS {
            return Err(format!(
                "This page is too big to preview (max {} KB)",
                MAX_PREVIEW_CHARS / 1024
            ));
        }
        // Only pages prepared by the page's sanitiser are stored.
        check_preview_html(html).map_err(|reason| {
            format!("This page wasn't prepared for a safe preview ({reason}).")
        })?;
        let mut inner = self.lock();
        self.sweep(&mut inner);
        if inner.creates.len() >= MAX_CREATES_PER_MINUTE {
            return Err("Too many previews in a minute. Wait a moment and try again.".to_owned());
        }
        let t = (self.now)();
        inner.creates.push_back(t);
        while inner.items.len() >= MAX_PREVIEWS {
            inner.items.pop_front(); // oldest first
        }
        let id = new_preview_id();
        inner.items.push_back(Item {
            id: id.clone(),
            html: html.to_owned(),
            at: t,
        });
        Ok(Created {
            url: format!("{ORIGIN}/{id}"),
            id,
        })
    }

    /// The stored page, or `None` (unknown, expired or not an id).
    pub fn get(&self, id: &str) -> Option<String> {
        if !is_preview_id(id) {
            return None;
        }
        let mut inner = self.lock();
        self.sweep(&mut inner);
        inner
            .items
            .iter()
            .find(|i| i.id == id)
            .map(|i| i.html.clone())
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        let mut inner = self.lock();
        self.sweep(&mut inner);
        inner.items.len()
    }
}

/// The preview page's own policy (LOCAL's `previewCsp`). JavaScript is off: `sandbox` with no
/// `allow-*` flags, every fetch directive `'none'` except inline styles and `data:` pictures and
/// fonts, and only the app page may frame it.
pub fn preview_csp() -> String {
    csp_with(false)
}

fn csp_with(scripts: bool) -> String {
    [
        if scripts {
            "sandbox allow-scripts"
        } else {
            "sandbox"
        },
        "default-src 'none'",
        if scripts {
            "script-src 'unsafe-inline'"
        } else {
            "script-src 'none'"
        },
        if scripts {
            "script-src-elem 'unsafe-inline'"
        } else {
            "script-src-elem 'none'"
        },
        "script-src-attr 'none'",
        "style-src 'unsafe-inline'",
        "img-src data:",
        "font-src data:",
        "media-src 'none'",
        "connect-src 'none'",
        "form-action 'none'",
        "base-uri 'none'",
        "frame-src 'none'",
        "child-src 'none'",
        "worker-src 'none'",
        "object-src 'none'",
        "manifest-src 'none'",
        &format!("frame-ancestors {APP_ORIGINS}"),
    ]
    .join("; ")
}

/// The self-test's probe page runs ONE inline script to look at its own window. Its policy is
/// the preview's with scripts allowed: everything else (no addresses, no IPC) stays the same,
/// so what the probe cannot reach, a real preview (scripts off) cannot either.
pub fn probe_csp() -> String {
    csp_with(true)
}

/// A response for the preview scheme: status, headers, body.
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

/// LOCAL's `previewHeaders`.
pub fn page_reply(html: &str, csp: String) -> Reply {
    Reply {
        status: 200,
        headers: vec![
            ("Content-Type", "text/html; charset=utf-8".to_owned()),
            ("Content-Security-Policy", csp),
            ("X-Content-Type-Options", "nosniff".to_owned()),
            ("X-DNS-Prefetch-Control", "off".to_owned()),
            ("Referrer-Policy", "no-referrer".to_owned()),
            ("Cross-Origin-Resource-Policy", "same-origin".to_owned()),
            ("Cross-Origin-Opener-Policy", "same-origin".to_owned()),
            (
                "Permissions-Policy",
                "camera=(), microphone=(), geolocation=(), usb=(), payment=(), display-capture=(), \
                 fullscreen=(), autoplay=(), clipboard-read=(), clipboard-write=(), serial=(), \
                 hid=(), bluetooth=(), midi=()"
                    .to_owned(),
            ),
            ("Cache-Control", "no-store".to_owned()),
        ],
        body: html.as_bytes().to_vec(),
    }
}

fn text_reply(status: u16, text: &str) -> Reply {
    Reply {
        status,
        headers: vec![
            ("Content-Type", "text/plain; charset=utf-8".to_owned()),
            (
                "Content-Security-Policy",
                "default-src 'none'; sandbox".to_owned(),
            ),
            ("X-Content-Type-Options", "nosniff".to_owned()),
            ("Cache-Control", "no-store".to_owned()),
        ],
        body: text.as_bytes().to_vec(),
    }
}

/// The path served for the self-test's probe (only when a probe page is given).
pub const PROBE_PATH: &str = "/selftest-probe";

/// Answers one request on the preview scheme (LOCAL's `servePreview`). `dest` is the request's
/// `Sec-Fetch-Dest` header when it has one: only a frame may load a preview. `probe` is the
/// self-test's probe page, `None` in every normal run.
pub fn serve(
    store: &PreviewStore,
    method: &str,
    path: &str,
    dest: Option<&str>,
    probe: Option<&str>,
) -> Reply {
    if method != "GET" {
        return text_reply(405, "Method not allowed");
    }
    if dest.is_some_and(|d| d != "iframe") {
        return text_reply(403, "Previews only open inside the app");
    }
    if let Some(probe) = probe
        && path == PROBE_PATH
    {
        return page_reply(probe, probe_csp());
    }
    let id = path.strip_prefix('/').unwrap_or("");
    match store.get(id) {
        Some(html) => page_reply(&html, preview_csp()),
        None => text_reply(404, "This preview has expired. Click Reload."),
    }
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
