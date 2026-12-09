//! S8b tests: the update settings and the check-then-ask flow, through the **real** updater
//! plugin on Tauri's mock runtime, against a local stand-in for GitHub (never github.com).
//!
//! The stand-in serves `latest.json` and a small payload signed with a throwaway minisign key
//! made for these tests only (`fixtures/`: the payload, its `.sig` and the public key; the
//! secret key was deleted after signing). The owner's real key is never involved. Nothing is
//! ever installed: `install` is only called where it must refuse.

use super::plugin::PluginSource;
#[cfg(windows)]
use super::service::Source;
use super::service::{NoSource, Release, Status, UpdateService};
use crate::diag::fake_ollama::FakeOllama;
use crate::test_support::TempDir;
use observatory_chats::SettingsStore;
use serde_json::{Value, json};
use std::io::Write;
use std::net::TcpStream;
#[cfg(windows)]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const PAYLOAD: &[u8] = include_bytes!("fixtures/update-payload.bin");
const PAYLOAD_SIG: &str = include_str!("fixtures/update-payload.bin.sig");
const TEST_PUBKEY: &str = include_str!("fixtures/test-updater-pubkey.txt");

/// The stand-in for GitHub: `/latest.json` and `/payload.exe`, recording every request head.
struct Github {
    server: FakeOllama,
    heads: Arc<Mutex<Vec<String>>>,
}

#[derive(Clone)]
struct Answer {
    version: &'static str,
    /// The payload served (the signature is always the real payload's).
    payload: Vec<u8>,
    status: u16,
    /// S9: whether `latest.json` also lists Linux, the way the release script writes it: the
    /// AppImage's own signature and its address on the release.
    linux: bool,
}

impl Github {
    fn start(answer: Answer) -> Self {
        let heads: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = Arc::clone(&heads);
        let base: Arc<Mutex<String>> = Arc::default();
        let base_for_server = Arc::clone(&base);
        let server = FakeOllama::start(move |req, s: &mut TcpStream| {
            log.lock().unwrap().push(req.head.clone());
            if answer.status != 200 {
                let _ = write!(
                    s,
                    "HTTP/1.1 {} Nope\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    answer.status
                );
                return;
            }
            match req.path.as_str() {
                "/latest.json" => {
                    let entry = json!({
                        "signature": PAYLOAD_SIG.trim(),
                        "url": format!("{}/payload.exe", base_for_server.lock().unwrap()),
                    });
                    let mut platforms = json!({"windows-x86_64": entry});
                    if answer.linux {
                        platforms["linux-x86_64"] = json!({
                            "signature": PAYLOAD_SIG.trim(),
                            "url": format!("{}/payload.AppImage", base_for_server.lock().unwrap()),
                        });
                    }
                    let body = json!({
                        "version": answer.version,
                        "notes": "Fixes:\n- <b>not bold</b>, shown as text\n- faster start",
                        "pub_date": "2026-12-20T10:00:00Z",
                        "platforms": platforms,
                    })
                    .to_string();
                    let _ = write!(
                        s,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                }
                "/payload.exe" | "/payload.AppImage" => {
                    let _ = write!(
                        s,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        answer.payload.len()
                    );
                    let _ = s.write_all(&answer.payload);
                }
                _ => {
                    let _ = write!(s, "HTTP/1.1 404 No\r\nContent-Length: 0\r\n\r\n");
                }
            }
        });
        *base.lock().unwrap() = format!("http://{}", server.addr);
        Self { server, heads }
    }

    fn endpoint(&self) -> String {
        format!("http://{}/latest.json", self.server.addr)
    }

    fn requests(&self) -> Vec<String> {
        self.heads.lock().unwrap().clone()
    }
}

fn answer(version: &'static str) -> Answer {
    Answer {
        version,
        payload: PAYLOAD.to_vec(),
        status: 200,
        linux: true,
    }
}

/// A mock-runtime app with the real updater plugin, configured like `tauri.conf.json` but with
/// the stand-in's address and the test key (plain HTTP is allowed for the loopback stand-in in
/// this test configuration only). The source sets the same address and key again.
fn mock_app(endpoint: &str) -> tauri::App<tauri::test::MockRuntime> {
    let mut context = tauri::test::mock_context(tauri::test::noop_assets());
    context.config_mut().plugins.0.insert(
        "updater".into(),
        json!({
            "pubkey": TEST_PUBKEY.trim(),
            "endpoints": [endpoint],
            "dangerousInsecureTransportProtocol": true,
            "windows": {"installMode": "passive"},
        }),
    );
    tauri::test::mock_builder()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .build(context)
        .expect("the mock app")
}

struct Rig {
    _dir: TempDir,
    settings: Arc<SettingsStore>,
    service: UpdateService,
    seen: Arc<Mutex<Vec<&'static str>>>,
    exits: Arc<AtomicUsize>,
    _app: tauri::App<tauri::test::MockRuntime>,
}

fn rig(github: &Github, settings: Value) -> Rig {
    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    let store = Arc::new(SettingsStore::open(&dir.0).unwrap());
    store
        .update(|s| {
            if let Some(u) = settings.get("updates") {
                s.set(
                    observatory_chats::UPDATES,
                    observatory_chats::JsonValue::from(u.clone()),
                );
            }
        })
        .unwrap();
    let app = mock_app(&github.endpoint());
    let exits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&exits);
    let source = PluginSource::for_test(
        app.handle().clone(),
        Arc::new(move || {
            counter.fetch_add(1, Ordering::AcqRel);
        }),
        github.endpoint(),
        TEST_PUBKEY.trim().to_owned(),
    );
    let seen: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let log = Arc::clone(&seen);
    let service = UpdateService::new(
        Arc::new(source),
        Arc::clone(&store),
        "0.1.0",
        Box::new(move |s: &Status| log.lock().unwrap().push(s.state)),
    );
    Rig {
        _dir: dir,
        settings: store,
        service,
        seen,
        exits,
        _app: app,
    }
}

fn told(mode: &str) -> Value {
    json!({"updates": {"mode": mode, "disclosed": true}})
}

#[test]
fn off_makes_no_request_at_all() {
    let github = Github::start(answer("0.2.0"));
    let r = rig(&github, told("off"));
    assert_eq!(r.service.on_startup(), "off: not checked");
    assert!(github.requests().is_empty(), "{:?}", github.requests());
    assert_eq!(r.service.status().state, "idle");
    assert!(r.seen.lock().unwrap().is_empty());
}

#[test]
fn nothing_is_checked_before_the_owner_has_been_told() {
    let github = Github::start(answer("0.2.0"));
    for settings in [json!({}), json!({"updates": {"mode": "download"}})] {
        let r = rig(&github, settings);
        assert_eq!(
            r.service.on_startup(),
            "not checked: the owner hasn't been told yet"
        );
    }
    assert!(github.requests().is_empty());
}

#[test]
fn ask_checks_once_shows_version_and_notes_and_downloads_nothing() {
    let github = Github::start(answer("0.2.0"));
    let r = rig(&github, told("ask"));
    assert_eq!(r.service.on_startup(), "checked");
    let s = r.service.status();
    assert_eq!(s.state, "available");
    assert_eq!(s.current, "0.1.0");
    assert_eq!(
        s.release,
        Some(Release {
            version: "0.2.0".into(),
            notes: "Fixes:\n- <b>not bold</b>, shown as text\n- faster start".into(),
            date: Some("2026-12-20T10:00:00Z".into()),
        })
    );
    assert_eq!(s.host, "github.com");
    assert!(s.checked_at.is_some());
    let requests = github.requests();
    assert_eq!(
        requests.len(),
        1,
        "one request, and no download before asking"
    );
    // What a check sends: the plain address (no version, platform or architecture), the
    // plugin's own User-Agent and Accept, and nothing about this PC or its chats.
    let head = requests[0].to_ascii_lowercase();
    assert!(head.starts_with("get /latest.json http/1.1"), "{head}");
    assert!(
        head.contains("user-agent: tauri-plugin-updater/2.10.1"),
        "{head}"
    );
    assert!(head.contains("accept: application/json"), "{head}");
    for leak in [
        "0.1.0",
        "windows",
        "x86_64",
        "observatory",
        "cookie",
        "authorization",
    ] {
        assert!(!head.contains(leak), "the check sent {leak:?}: {head}");
    }
    assert_eq!(*r.seen.lock().unwrap(), ["checking", "available"]);
    assert_eq!(s.can_install, cfg!(windows));
    downloads_when_asked(&r, &github);
}

/// The owner says yes: downloaded and its signature checked, then it asks to restart.
#[cfg(windows)]
fn downloads_when_asked(r: &Rig, github: &Github) {
    let mut progress = Vec::new();
    let s = r.service.download(|p| progress.push(p)).unwrap();
    assert_eq!(s.state, "ready");
    assert_eq!(github.requests().len(), 2);
    assert!(github.requests()[1].starts_with("GET /payload.exe"));
    let last = progress.last().unwrap();
    assert_eq!(last["received"], PAYLOAD.len() as u64);
    assert_eq!(last["total"], PAYLOAD.len() as u64);
    assert_eq!(r.exits.load(Ordering::Acquire), 0, "nothing was installed");
}

/// S9, Linux: the owner is told a version exists; nothing is downloaded, and the page opens the
/// releases page instead.
#[cfg(not(windows))]
fn downloads_when_asked(r: &Rig, github: &Github) {
    let err = r.service.download(|_| {}).unwrap_err();
    assert_eq!(err, super::service::NO_DOWNLOAD_HERE);
    let s = r.service.status();
    assert_eq!(s.state, "available", "still says a version exists");
    assert!(!s.can_install);
    assert_eq!(s.releases_page, super::RELEASES_PAGE);
    assert_eq!(github.requests().len(), 1, "nothing downloaded");
    assert!(r.service.install().is_err());
    assert_eq!(r.exits.load(Ordering::Acquire), 0);
}

#[test]
#[cfg(windows)]
fn download_mode_checks_and_downloads_then_waits_to_be_asked_to_restart() {
    let github = Github::start(answer("0.2.0"));
    let r = rig(&github, told("download"));
    assert_eq!(r.service.on_startup(), "checked and downloaded");
    let s = r.service.status();
    assert_eq!(s.state, "ready");
    assert_eq!(s.release.unwrap().version, "0.2.0");
    assert_eq!(github.requests().len(), 2);
    assert_eq!(
        r.exits.load(Ordering::Acquire),
        0,
        "never installed by itself"
    );
}

/// S9: Linux's `download` mode only checks.
#[test]
#[cfg(not(windows))]
fn download_mode_only_checks_on_linux() {
    let github = Github::start(answer("0.2.0"));
    let r = rig(&github, told("download"));
    assert_eq!(r.service.on_startup(), "checked");
    let s = r.service.status();
    assert_eq!(s.state, "available");
    assert_eq!(s.release.unwrap().version, "0.2.0");
    assert_eq!(github.requests().len(), 1);
}

/// S9: the release script signs the AppImage and lists it as `linux-x86_64`. Observatory on
/// Linux still only says a version exists: in every mode, and when the owner asks to download
/// or install, nothing but `latest.json` is ever fetched and nothing is installed.
#[test]
#[cfg(not(windows))]
fn a_signed_linux_entry_is_only_announced_never_downloaded_or_installed() {
    for mode in ["ask", "download", "off"] {
        let github = Github::start(answer("0.2.0"));
        let r = rig(&github, told(mode));
        r.service.on_startup();
        let s = r.service.check().unwrap();
        assert_eq!(s.state, "available", "{mode}: {s:?}");
        assert_eq!(s.release.unwrap().version, "0.2.0");
        assert!(!s.can_install, "{mode}");
        assert_eq!(
            r.service.download(|_| {}).unwrap_err(),
            super::service::NO_DOWNLOAD_HERE
        );
        assert!(r.service.install().is_err(), "{mode}");
        assert_eq!(r.service.status().state, "available", "{mode}");
        let requests = github.requests();
        assert!(!requests.is_empty(), "{mode}");
        for head in &requests {
            assert!(
                head.starts_with("GET /latest.json"),
                "{mode}: fetched {head}"
            );
        }
        assert_eq!(
            r.exits.load(Ordering::Acquire),
            0,
            "{mode}: nothing installed"
        );
    }
}

/// S9: update information that doesn't list this system is no update, not a failure (a
/// release published without the Linux packages lists Windows only).
#[test]
#[cfg(not(windows))]
fn update_information_without_this_system_is_no_update() {
    for version in ["0.2.0", "0.1.0"] {
        let github = Github::start(Answer {
            linux: false,
            ..answer(version)
        });
        let r = rig(&github, told("ask"));
        assert_eq!(r.service.on_startup(), "checked");
        let s = r.service.status();
        assert_eq!(s.state, "none", "{version}: {s:?}");
        assert_eq!(s.release, None);
        assert_eq!(s.reason, None);
    }
}

#[test]
fn up_to_date_says_so() {
    let github = Github::start(answer("0.1.0"));
    let r = rig(&github, told("ask"));
    let s = r.service.check().unwrap();
    assert_eq!(s.state, "none");
    assert_eq!(s.release, None);
    assert!(r.service.download(|_| {}).is_err(), "nothing to download");
}

#[test]
#[cfg(windows)]
fn a_payload_that_does_not_match_its_signature_is_refused() {
    let mut bad = PAYLOAD.to_vec();
    bad[1000] ^= 0xFF;
    let github = Github::start(Answer {
        payload: bad,
        ..answer("0.2.0")
    });
    let r = rig(&github, told("ask"));
    r.service.check().unwrap();
    let err = r.service.download(|_| {}).unwrap_err();
    assert!(err.contains("signature did not match"), "{err}");
    let s = r.service.status();
    assert_eq!(s.state, "failed");
    assert_eq!(s.reason.as_deref(), Some(err.as_str()));
    assert!(
        r.service.install().is_err(),
        "a refused download can't be installed"
    );
    assert_eq!(r.exits.load(Ordering::Acquire), 0);
}

#[test]
fn a_failed_check_is_said_plainly() {
    let github = Github::start(Answer {
        status: 404,
        ..answer("0.2.0")
    });
    let r = rig(&github, told("ask"));
    assert_eq!(r.service.on_startup(), "check failed");
    let s = r.service.status();
    assert_eq!(s.state, "failed");
    assert!(
        s.reason
            .unwrap()
            .contains("GitHub did not return usable update information")
    );
}

#[test]
fn check_now_works_even_when_off_because_the_owner_asked() {
    let github = Github::start(answer("0.2.0"));
    let r = rig(&github, told("off"));
    assert_eq!(r.service.check().unwrap().state, "available");
    assert_eq!(github.requests().len(), 1);
    assert_eq!(r.service.status().mode, "off");
    // Turning updates back on is an ordinary setting.
    r.settings
        .update(|s| {
            s.set(
                observatory_chats::UPDATES,
                observatory_chats::JsonValue::from(json!({"mode": "ask", "disclosed": true})),
            );
        })
        .unwrap();
    assert_eq!(r.service.status().mode, "ask");
}

#[test]
fn install_needs_a_downloaded_and_checked_update() {
    let github = Github::start(answer("0.2.0"));
    let r = rig(&github, told("ask"));
    assert!(
        r.service
            .install()
            .unwrap_err()
            .contains("isn't downloaded yet")
    );
    r.service.check().unwrap();
    assert!(
        r.service
            .install()
            .unwrap_err()
            .contains("isn't downloaded yet")
    );
    assert_eq!(r.exits.load(Ordering::Acquire), 0);
}

/// A source that blocks its download until cancelled, to test Cancel without a network.
#[cfg(windows)]
struct Slow;

#[cfg(windows)]
impl Source for Slow {
    fn check(&self) -> Result<Option<Release>, String> {
        Ok(Some(Release {
            version: "9.9.9".into(),
            notes: String::new(),
            date: None,
        }))
    }
    fn download(
        &self,
        progress: &mut dyn FnMut(u64, Option<u64>),
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let mut n = 0;
        while !cancel.load(Ordering::Acquire) {
            n += 1;
            progress(n, Some(1_000_000));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Ok(())
    }
    fn install(&self) -> Result<(), String> {
        panic!("never installed in a test")
    }
}

#[test]
#[cfg(windows)]
fn cancel_stops_a_download_and_goes_back_to_asking() {
    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    let service = Arc::new(UpdateService::new(
        Arc::new(Slow),
        Arc::new(SettingsStore::open(&dir.0).unwrap()),
        "0.1.0",
        Box::new(|_| {}),
    ));
    service.check().unwrap();
    let worker = Arc::clone(&service);
    let t = std::thread::spawn(move || worker.download(|_| {}));
    while service.status().state != "downloading" {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(service.check().unwrap_err().contains("already under way"));
    assert!(service.cancel());
    let s = t.join().unwrap().unwrap();
    assert_eq!(s.state, "available");
    assert_eq!(s.received, 0);
    assert!(!service.cancel());
}

#[test]
fn the_self_tests_never_check() {
    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    let service = UpdateService::new(
        Arc::new(NoSource),
        Arc::new(SettingsStore::open(&dir.0).unwrap()),
        "0.1.0",
        Box::new(|_| {}),
    );
    assert!(service.check().is_err());
}

#[test]
fn the_app_config_names_the_releases_repo_the_owners_key_and_update_mode() {
    let conf: Value = serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    let u = &conf["plugins"]["updater"];
    assert_eq!(u["pubkey"], super::PUBKEY);
    assert_eq!(u["endpoints"], json!([super::ENDPOINT]));
    assert_eq!(
        u["windows"]["installMode"], "passive",
        "the NSIS update mode with /P /R /UPDATE"
    );
    assert!(u.get("dangerousInsecureTransportProtocol").is_none());
    assert!(u.get("dangerousAcceptInvalidCerts").is_none());
    assert!(u.get("dangerousAcceptInvalidHostnames").is_none());
    assert!(super::ENDPOINT.starts_with("https://github.com/Zeadows/Observatory-releases/"));
    // The key's ID, as the owner gave it.
    let decoded =
        String::from_utf8(base64_decode(super::PUBKEY).expect("the key is base64")).unwrap();
    assert!(
        decoded.contains("minisign public key: FED2AEFFE05C5DF1"),
        "{decoded}"
    );
    // The release build makes no updater artifacts unless the release overlay asks.
    assert!(conf["bundle"].get("createUpdaterArtifacts").is_none());
    // S8b review: the minisign signature covers the installer, not the version label in
    // latest.json. The plugin offers only a higher label (no `version_comparator` is set), and
    // the installer itself refuses to go below the installed version in the silent, passive
    // and update modes (the bundler's ALLOWDOWNGRADES), so an older signed installer served
    // under a newer label can't downgrade a copy through the updater.
    assert_eq!(conf["bundle"]["windows"]["allowDowngrades"], json!(false));
    let plugin = include_str!("plugin.rs");
    assert!(
        !plugin.contains("version_comparator"),
        "downgrades stay off in the plugin too"
    );
}

/// Plain base64 (standard alphabet), enough for the key check above.
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for c in text.trim().bytes().filter(|c| *c != b'=') {
        let v = ABC.iter().position(|x| *x == c)? as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}
