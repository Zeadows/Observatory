//! Ported from LOCAL's `tests/preview.test.js` (store limits, the preview's own policy, direct
//! access, ids), adapted to a URI scheme instead of an HTTP route.

use super::*;
use std::sync::{Arc, Mutex};

fn doc(body: &str) -> String {
    format!("<!doctype html><html><head><meta charset=\"utf-8\"></head><body>{body}</body></html>")
}

/// A store whose clock the test moves.
fn clocked() -> (PreviewStore, Arc<Mutex<Instant>>) {
    let t = Arc::new(Mutex::new(Instant::now()));
    let clock = Arc::clone(&t);
    (PreviewStore::with_clock(move || *clock.lock().unwrap()), t)
}

fn advance(t: &Arc<Mutex<Instant>>, d: Duration) {
    *t.lock().unwrap() += d;
}

#[test]
fn keeps_at_most_20_forgets_after_30_minutes_and_limits_creates_per_minute() {
    let (s, t) = clocked();
    let mut ids = Vec::new();
    for i in 0..MAX_PREVIEWS + 5 {
        ids.push(s.create(&doc(&format!("<p>{i}</p>"))).unwrap().id);
        advance(&t, Duration::from_millis(2_500)); // 25 creates over ~60 s stays under the limit
    }
    assert_eq!(s.len(), MAX_PREVIEWS);
    assert_eq!(s.get(&ids[0]), None, "the oldest went first");
    assert_eq!(
        s.get(ids.last().unwrap()),
        Some(doc(&format!("<p>{}</p>", MAX_PREVIEWS + 4)))
    );
    advance(&t, PREVIEW_TTL + Duration::from_millis(1));
    assert_eq!(s.len(), 0, "expired");
    for _ in 0..MAX_CREATES_PER_MINUTE {
        s.create(&doc("<p>x</p>")).unwrap();
    }
    assert_eq!(
        s.create(&doc("<p>x</p>")).unwrap_err(),
        "Too many previews in a minute. Wait a moment and try again."
    );
    advance(&t, Duration::from_millis(60_001));
    assert!(s.create(&doc("<p>x</p>")).is_ok());
    assert_eq!(s.len(), MAX_PREVIEWS);
}

#[test]
fn refuses_empty_oversized_and_unprepared_pages() {
    let s = PreviewStore::default();
    assert_eq!(s.create("   ").unwrap_err(), "Nothing to preview");
    let big = doc(&format!("<p>{}</p>", "x".repeat(MAX_PREVIEW_CHARS)));
    assert_eq!(
        s.create(&big).unwrap_err(),
        "This page is too big to preview (max 512 KB)"
    );
    let raw = s
        .create("<!doctype html><html><head></head><body><script>alert(1)</script></body></html>")
        .unwrap_err();
    assert_eq!(
        raw,
        "This page wasn't prepared for a safe preview (<script> is not allowed)."
    );
    let ok = s.create(&doc("<p class=\"a\">ok</p>")).unwrap();
    assert!(is_preview_id(&ok.id));
    let origin = if cfg!(target_os = "linux") {
        "preview://localhost"
    } else {
        "http://preview.localhost"
    };
    assert_eq!(ok.url, format!("{origin}/{}", ok.id));
    // Ids never repeat.
    let other = s.create(&doc("<p>b</p>")).unwrap();
    assert_ne!(ok.id, other.id);
}

#[test]
fn a_preview_is_served_with_its_own_strict_policy() {
    let s = PreviewStore::default();
    let page = doc("<h1>Synthetic test page</h1>");
    let id = s.create(&page).unwrap().id;
    let r = serve(&s, "GET", &format!("/{id}"), Some("iframe"), None);
    assert_eq!(r.status, 200);
    assert_eq!(r.body, page.as_bytes(), "exactly the page, nothing added");
    let header = |name: &str| {
        r.headers
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.clone())
    };
    let csp = header("Content-Security-Policy").unwrap();
    assert_eq!(csp, preview_csp());
    let parts: Vec<&str> = csp.split("; ").collect();
    assert_eq!(parts[0], "sandbox", "no allow-* flags at all");
    for d in [
        "default-src 'none'",
        "script-src 'none'",
        "script-src-elem 'none'",
        "script-src-attr 'none'",
        "connect-src 'none'",
        "form-action 'none'",
        "base-uri 'none'",
        "frame-src 'none'",
        "child-src 'none'",
        "worker-src 'none'",
        "object-src 'none'",
        "manifest-src 'none'",
        "media-src 'none'",
        "img-src data:",
        "font-src data:",
        "frame-ancestors http://tauri.localhost tauri://localhost",
    ] {
        assert!(parts.contains(&d), "{d}");
    }
    for bad in [
        "allow-",
        "unsafe-eval",
        "*",
        "https:",
        "blob:",
        "'self'",
        "ipc",
    ] {
        assert!(!csp.contains(bad), "{bad} in {csp}");
    }
    assert_eq!(header("X-Content-Type-Options").as_deref(), Some("nosniff"));
    assert_eq!(header("Referrer-Policy").as_deref(), Some("no-referrer"));
    assert_eq!(header("Cache-Control").as_deref(), Some("no-store"));
    assert!(
        header("Permissions-Policy")
            .unwrap()
            .contains("camera=(), microphone=()")
    );
    assert_eq!(header("Access-Control-Allow-Origin"), None);
    assert_eq!(header("Location"), None);
    // Without a Sec-Fetch-Dest header (it is not always sent to a custom scheme) it still works.
    assert_eq!(serve(&s, "GET", &format!("/{id}"), None, None).status, 200);
}

#[test]
fn direct_access_methods_and_tricky_ids_are_refused() {
    let s = PreviewStore::default();
    let id = s.create(&doc("<p>Synthetic test page</p>")).unwrap().id;
    for dest in ["document", "image", "empty", "script"] {
        let r = serve(&s, "GET", &format!("/{id}"), Some(dest), None);
        assert_eq!(r.status, 403, "{dest}");
        assert!(!String::from_utf8_lossy(&r.body).contains("Synthetic"));
    }
    for method in ["POST", "PUT", "DELETE", "OPTIONS", "HEAD"] {
        assert_eq!(
            serve(&s, method, &format!("/{id}"), Some("iframe"), None).status,
            405,
            "{method}"
        );
    }
    let a32 = format!("/{}", "a".repeat(32));
    let g32 = format!("/{}", "g".repeat(32));
    let a33 = format!("/{}", "a".repeat(33));
    for p in [
        "/",
        "/abc",
        g32.as_str(),
        a32.as_str(),
        a33.as_str(),
        "/..%2fsettings",
        "/%00",
        "/../x",
    ] {
        let r = serve(&s, "GET", p, Some("iframe"), None);
        assert_eq!(r.status, 404, "{p}");
    }
    // The probe exists only when the self-test gives one.
    assert_eq!(
        serve(&s, "GET", PROBE_PATH, Some("iframe"), None).status,
        404
    );
    let probe = serve(&s, "GET", PROBE_PATH, Some("iframe"), Some("<p>probe</p>"));
    assert_eq!(probe.status, 200);
    let csp = &probe
        .headers
        .iter()
        .find(|(n, _)| *n == "Content-Security-Policy")
        .unwrap()
        .1;
    assert!(csp.starts_with("sandbox allow-scripts; default-src 'none'"));
    assert!(csp.contains("connect-src 'none'") && csp.contains("img-src data:"));
    assert!(!csp.contains("allow-same-origin"));
}

/// S9: the app's policy names the preview frame in this webview's spelling, and nothing else
/// in it changes (Windows: not at all).
#[test]
fn the_app_policy_frames_previews_in_this_webviews_spelling() {
    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    let csp = conf["app"]["security"]["csp"].as_str().unwrap();
    assert!(csp.contains("frame-src http://preview.localhost;"), "{csp}");
    let here = app_csp_for_this_webview(csp);
    if cfg!(target_os = "linux") {
        assert!(here.contains("frame-src preview://localhost;"), "{here}");
        assert!(!here.contains("preview.localhost"), "{here}");
        assert_eq!(
            here.replace(
                "frame-src preview://localhost",
                "frame-src http://preview.localhost"
            ),
            csp
        );
    } else {
        assert_eq!(here, csp);
    }
}
