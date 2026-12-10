//! S8b tests: the one-click Ollama install (download progress, cancel, HTTP failure, a cut
//! connection, the signature check before running, the refusal to run an unverified file) and
//! the signature gate on the `ollama.exe` that On starts, with "Allow an unsigned Ollama" and
//! its native confirmation.
//!
//! Never contacts ollama.com and never runs a real installer: a local HTTP server stands in for
//! ollama.com, Windows' own curl.exe downloads from it, and a recording runner stands in for the
//! installer. Signed files are Microsoft's own programs (a valid signature from the wrong
//! publisher, or from the pinned publisher when the tests pin Microsoft); unsigned files are
//! copies of this test binary.

use super::install::{
    self, FILE_NAME, Installer, Outcome, Runner, content_length, curl_failure, last_status,
};
use super::trust;
use crate::diag::fake_ollama::FakeOllama;
use crate::permissions::confirm::{NoDialog, Scripted};
use crate::permissions::engine::PermissionEngine;
use crate::test_support::TempDir;
use observatory_chats::SettingsStore;
use observatory_core::signature::{self, Publisher};
use serde_json::{Value, json};
use std::fs::File;
use std::io::Write;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MICROSOFT: Publisher = Publisher {
    organization: "Microsoft Corporation",
    common_name: "Microsoft Corporation",
};

/// A Microsoft program with an embedded signature (see `observatory_core::signature`'s tests).
pub fn microsoft_signed() -> PathBuf {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(r) = std::env::var_os("SystemRoot").map(PathBuf::from) {
        candidates.push(r.join(r"System32\MpSigStub.exe"));
    }
    if let Some(p) = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from) {
        candidates.push(p.join(r"Microsoft\Edge\Application\msedge.exe"));
        if let Ok(dirs) = std::fs::read_dir(p.join(r"Microsoft\EdgeWebView\Application")) {
            for d in dirs.flatten() {
                candidates.push(d.path().join("msedgewebview2.exe"));
            }
        }
    }
    candidates
        .into_iter()
        .find(|c| {
            signature::open_locked(c)
                .is_ok_and(|f| signature::check_publisher(c, &f, MICROSOFT).is_ok())
        })
        .expect("no Microsoft-signed program with an embedded signature on this PC")
}

/// Records what it was asked to run instead of running it.
#[derive(Default)]
struct Recorder {
    ran: Mutex<Vec<PathBuf>>,
    /// Whether the file could be written while the runner held it (it must not).
    writable_while_held: AtomicBool,
}

impl Runner for Recorder {
    fn run(&self, exe: &Path, held: File) -> Result<Option<i32>, String> {
        let writable = std::fs::OpenOptions::new().write(true).open(exe).is_ok();
        self.writable_while_held.store(writable, Ordering::Release);
        self.ran.lock().unwrap().push(exe.to_path_buf());
        assert!(signature::check_publisher(exe, &held, MICROSOFT).is_ok());
        drop(held);
        Ok(Some(0))
    }
}

/// How the stand-in for ollama.com answers.
#[derive(Clone)]
enum Serve {
    /// The bytes in `parts` pieces, a pause between them.
    File {
        bytes: Arc<Vec<u8>>,
        parts: usize,
        pause: Duration,
    },
    /// An HTTP error.
    Status(u16),
    /// Promises `promised` bytes, sends `sent`, then closes.
    Cut { promised: usize, sent: usize },
    /// A redirect to another path on the same server, then the file.
    Redirect(Arc<Vec<u8>>),
    /// No Content-Length: `size` bytes in pieces, then the connection closes (curl can't
    /// apply --max-filesize up front).
    Unsized { size: usize },
}

fn serve(how: Serve) -> FakeOllama {
    FakeOllama::start(move |req, s: &mut TcpStream| match &how {
        Serve::File {
            bytes,
            parts,
            pause,
        } => send_file(s, bytes, *parts, *pause),
        Serve::Status(code) => {
            let _ = write!(
                s,
                "HTTP/1.1 {code} Nope\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope"
            );
        }
        Serve::Cut { promised, sent } => {
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Length: {promised}\r\nConnection: close\r\n\r\n"
            );
            let _ = s.write_all(&vec![b'M'; *sent]);
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        Serve::Unsized { size } => {
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n"
            );
            let piece = vec![b'M'; 16 * 1024];
            let mut sent = 0;
            while sent < *size {
                if s.write_all(&piece).is_err() {
                    return;
                }
                let _ = s.flush();
                sent += piece.len();
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        Serve::Redirect(bytes) => {
            if req.path == "/download/OllamaSetup.exe" {
                let _ = write!(
                    s,
                    "HTTP/1.1 302 Found\r\nLocation: /real/OllamaSetup.exe\r\nContent-Length: 0\r\n\r\n"
                );
            } else {
                send_file(s, bytes, 4, Duration::from_millis(30));
            }
        }
    })
}

fn send_file(s: &mut TcpStream, bytes: &[u8], parts: usize, pause: Duration) {
    let _ = write!(
        s,
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    let size = bytes.len().div_ceil(parts.max(1)).max(1);
    for chunk in bytes.chunks(size) {
        if s.write_all(chunk).is_err() {
            return;
        }
        let _ = s.flush();
        std::thread::sleep(pause);
    }
}

fn url(server: &FakeOllama) -> String {
    format!("http://{}/download/OllamaSetup.exe", server.addr)
}

struct Setup {
    _dir: TempDir,
    downloads: PathBuf,
    installer: Installer,
    runner: Arc<Recorder>,
    _server: FakeOllama,
}

impl Setup {
    fn installer_url(&self) -> String {
        url(&self._server)
    }
}

fn setup(how: Serve, publisher: Publisher) -> Setup {
    let dir = TempDir::new();
    let downloads = dir.0.join("downloads");
    let server = serve(how);
    let runner = Arc::new(Recorder::default());
    let installer = Installer::for_test(
        downloads.clone(),
        url(&server),
        publisher,
        runner.clone() as Arc<dyn Runner>,
    );
    Setup {
        _dir: dir,
        downloads,
        installer,
        runner,
        _server: server,
    }
}

fn left_behind(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn signed_bytes() -> Arc<Vec<u8>> {
    Arc::new(std::fs::read(microsoft_signed()).unwrap())
}

fn unsigned_bytes() -> Arc<Vec<u8>> {
    Arc::new(std::fs::read(std::env::current_exe().unwrap()).unwrap())
}

#[test]
fn a_signed_installer_is_downloaded_with_progress_checked_and_run_then_deleted() {
    let bytes = signed_bytes();
    let len = bytes.len() as u64;
    let s = setup(
        Serve::File {
            bytes,
            parts: 8,
            pause: Duration::from_millis(120),
        },
        MICROSOFT,
    );
    let mut seen: Vec<Value> = Vec::new();
    let outcome = s.installer.install(|p| seen.push(p)).unwrap();
    assert_eq!(outcome, Outcome::Ran(Some(0)));
    let ran = s.runner.ran.lock().unwrap().clone();
    assert_eq!(
        ran,
        [s.downloads.join(FILE_NAME)],
        "run once, from the downloads folder"
    );
    assert!(
        !s.runner.writable_while_held.load(Ordering::Acquire),
        "nobody could change the file between the check and the start"
    );
    let downloading: Vec<&Value> = seen
        .iter()
        .filter(|p| p["phase"] == "downloading")
        .collect();
    assert!(downloading.len() >= 2, "{seen:?}");
    assert!(
        downloading
            .iter()
            .any(|p| p["total"] == len && p["received"].as_u64().unwrap() < len),
        "progress counts towards the size the server announced: {seen:?}"
    );
    let phases: Vec<&str> = seen.iter().filter_map(|p| p["phase"].as_str()).collect();
    let checking = phases.iter().position(|p| *p == "checking").unwrap();
    let installing = phases.iter().position(|p| *p == "installing").unwrap();
    assert!(checking < installing);
    assert!(
        left_behind(&s.downloads).is_empty(),
        "the installer is deleted afterwards"
    );
    assert!(!s.installer.busy());
}

#[test]
fn a_redirect_is_followed() {
    let s = setup(Serve::Redirect(signed_bytes()), MICROSOFT);
    assert_eq!(s.installer.install(|_| {}).unwrap(), Outcome::Ran(Some(0)));
}

#[test]
fn cancel_ends_the_download_and_leaves_nothing() {
    let s = Arc::new(setup(
        Serve::File {
            bytes: signed_bytes(),
            parts: 200,
            pause: Duration::from_millis(100),
        },
        MICROSOFT,
    ));
    let installer = Arc::clone(&s);
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancelled);
    let outcome = s
        .installer
        .install(move |p| {
            if p["received"].as_u64().unwrap_or(0) > 0 && !flag.swap(true, Ordering::AcqRel) {
                assert!(installer.installer.cancel(), "a download is running");
            }
        })
        .unwrap();
    assert_eq!(outcome, Outcome::Cancelled);
    assert!(cancelled.load(Ordering::Acquire));
    assert!(s.runner.ran.lock().unwrap().is_empty(), "nothing was run");
    assert!(
        left_behind(&s.downloads).is_empty(),
        "{:?}",
        left_behind(&s.downloads)
    );
    assert!(!s.installer.cancel(), "nothing left to cancel");
}

#[test]
fn an_http_error_is_said_plainly_and_nothing_is_kept() {
    let s = setup(Serve::Status(404), MICROSOFT);
    let err = s.installer.install(|_| {}).unwrap_err();
    assert!(
        err.contains("ollama.com answered with an error (404)"),
        "{err}"
    );
    assert!(err.contains("Nothing was installed"), "{err}");
    assert!(s.runner.ran.lock().unwrap().is_empty());
    assert!(left_behind(&s.downloads).is_empty());
}

#[test]
fn a_cut_connection_deletes_the_partial_file() {
    let s = setup(
        Serve::Cut {
            promised: 1_000_000,
            sent: 20_000,
        },
        MICROSOFT,
    );
    let err = s.installer.install(|_| {}).unwrap_err();
    assert!(err.contains("could not be downloaded"), "{err}");
    assert!(err.contains("partial file was deleted"), "{err}");
    assert!(s.runner.ran.lock().unwrap().is_empty());
    assert!(
        left_behind(&s.downloads).is_empty(),
        "{:?}",
        left_behind(&s.downloads)
    );
}

/// S8b review: without a Content-Length, Observatory watches the growing file and stops
/// curl past the limit; nothing is kept or run.
#[test]
fn a_download_without_a_size_is_stopped_past_the_limit() {
    let s = setup(Serve::Unsized { size: 4_000_000 }, MICROSOFT);
    let installer = Installer::for_test(
        s.downloads.clone(),
        s.installer_url(),
        MICROSOFT,
        s.runner.clone() as Arc<dyn Runner>,
    )
    .with_max_bytes(200_000);
    let started = std::time::Instant::now();
    let err = installer.install(|_| {}).unwrap_err();
    assert!(err.contains("larger than any Ollama installer"), "{err}");
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "stopped early, not after the whole file: {:?}",
        started.elapsed()
    );
    assert!(s.runner.ran.lock().unwrap().is_empty());
    assert!(
        left_behind(&s.downloads).is_empty(),
        "{:?}",
        left_behind(&s.downloads)
    );
}

/// S8b review: curl gets an empty environment but SystemRoot, so no CA bundle, proxy or
/// config file comes from variables.
#[test]
fn curl_runs_with_a_plain_environment() {
    // What the app's own curl command is given: SystemRoot only, from Windows itself.
    let s = setup(Serve::Status(404), MICROSOFT);
    let c = s.installer.curl_command();
    let envs: Vec<_> = c.get_envs().collect();
    assert_eq!(envs.len(), 1, "{envs:?}");
    assert_eq!(envs[0].0, "SystemRoot");
    let win = observatory_core::sysdirs::windows_directory().unwrap();
    assert_eq!(envs[0].1, Some(win.as_os_str()));
    assert_eq!(c.get_args().next().unwrap(), "-q", "-q must come first");
    // And that it really clears what the parent has: a child given the same treatment sees
    // neither inherited variables (PATH, USERPROFILE) nor ones set for it earlier.
    let cmd = observatory_core::sysdirs::system_directory()
        .unwrap()
        .join("cmd.exe");
    let mut probe = std::process::Command::new(cmd);
    probe
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("CURL_CA_BUNDLE", "C:\\x.pem");
    install::plain_env(&mut probe);
    let out = probe.args(["/d", "/c", "set"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_ascii_uppercase();
    for gone in [
        "HTTPS_PROXY=",
        "CURL_CA_BUNDLE=",
        "\nPATH=",
        "USERPROFILE=",
        "APPDATA=",
    ] {
        assert!(!format!("\n{text}").contains(gone), "{gone} leaked: {text}");
    }
    assert!(text.contains("SYSTEMROOT="), "{text}");
}

/// S8b review: an installer left by an install that never finished is deleted at start-up;
/// other files in the folder are not touched.
#[test]
fn leftovers_of_an_unfinished_install_are_swept_at_start_up() {
    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    for name in [
        "OllamaSetup.exe",
        "OllamaSetup.exe.part",
        "OllamaSetup.exe.headers",
        "keep.txt",
    ] {
        std::fs::write(dir.0.join(name), "x").unwrap();
    }
    assert_eq!(install::sweep_leftovers(&dir.0), 3);
    assert_eq!(left_behind(&dir.0), vec!["keep.txt".to_owned()]);
    assert_eq!(install::sweep_leftovers(&dir.0.join("missing")), 0);
}

#[test]
fn an_unsigned_download_is_deleted_and_never_run() {
    let s = setup(
        Serve::File {
            bytes: unsigned_bytes(),
            parts: 2,
            pause: Duration::ZERO,
        },
        signature::OLLAMA,
    );
    let err = s.installer.install(|_| {}).unwrap_err();
    assert!(
        err.contains("was not run because it has no signature"),
        "{err}"
    );
    assert!(err.contains("It was deleted"), "{err}");
    assert!(s.runner.ran.lock().unwrap().is_empty());
    assert!(left_behind(&s.downloads).is_empty());
}

#[test]
fn a_download_signed_by_someone_else_is_refused() {
    let s = setup(
        Serve::File {
            bytes: signed_bytes(),
            parts: 2,
            pause: Duration::ZERO,
        },
        signature::OLLAMA,
    );
    let err = s.installer.install(|_| {}).unwrap_err();
    assert!(
        err.contains("is signed by Microsoft Corporation, not by Ollama Inc."),
        "{err}"
    );
    assert!(s.runner.ran.lock().unwrap().is_empty());
}

#[test]
fn a_download_changed_after_signing_is_refused() {
    let mut bytes = std::fs::read(microsoft_signed()).unwrap();
    let i = bytes.len() / 3;
    bytes[i] ^= 0xFF;
    let s = setup(
        Serve::File {
            bytes: Arc::new(bytes),
            parts: 2,
            pause: Duration::ZERO,
        },
        MICROSOFT,
    );
    let err = s.installer.install(|_| {}).unwrap_err();
    assert!(err.contains("was changed after it was signed"), "{err}");
    assert!(s.runner.ran.lock().unwrap().is_empty());
    assert!(left_behind(&s.downloads).is_empty());
}

#[test]
fn an_unverified_file_is_never_run_even_when_asked_directly() {
    let s = setup(Serve::Status(500), signature::OLLAMA);
    std::fs::create_dir_all(&s.downloads).unwrap();
    std::fs::copy(
        std::env::current_exe().unwrap(),
        s.downloads.join(FILE_NAME),
    )
    .unwrap();
    let err = s.installer.run_checked(&mut |_| {}).unwrap_err();
    assert!(err.contains("has no signature"), "{err}");
    assert!(s.runner.ran.lock().unwrap().is_empty());
    assert!(
        !s.downloads.join(FILE_NAME).exists(),
        "the refused file is deleted"
    );
}

#[test]
fn one_install_at_a_time() {
    let s = Arc::new(setup(
        Serve::File {
            bytes: signed_bytes(),
            parts: 100,
            pause: Duration::from_millis(50),
        },
        MICROSOFT,
    ));
    let second = Arc::clone(&s);
    let tried = Arc::new(Mutex::new(None::<String>));
    let record = Arc::clone(&tried);
    s.installer
        .install(move |_| {
            let mut slot = record.lock().unwrap();
            if slot.is_none() {
                *slot = Some(second.installer.install(|_| {}).unwrap_err());
                second.installer.cancel();
            }
        })
        .unwrap();
    assert!(
        tried
            .lock()
            .unwrap()
            .as_deref()
            .unwrap()
            .contains("already being installed")
    );
}

#[test]
fn release_builds_download_only_from_ollama_com_over_https() {
    assert_eq!(
        install::OLLAMA_SETUP_URL,
        "https://ollama.com/download/OllamaSetup.exe"
    );
    let curl = install::system_curl().expect("Windows names System32");
    assert!(
        curl.to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(r"\system32\curl.exe"),
        "{}",
        curl.display()
    );
    assert_eq!(
        curl.parent(),
        observatory_core::sysdirs::system_directory().as_deref(),
        "from GetSystemDirectoryW, not the SystemRoot variable"
    );
    assert!(!include_str!("install.rs").contains("var_os(\"SystemRoot\")"));
    assert!(curl.is_absolute());
    // The test-only address and plain HTTP exist only in test builds.
    let source = include_str!("install.rs");
    for marker in ["local_http: bool", "fn for_test(", "\"=http\""] {
        let at = source.find(marker).unwrap_or_else(|| panic!("{marker}"));
        let before = &source[..at];
        let attr = before.rfind("#[cfg(test)]").expect(marker);
        assert!(
            !before[attr..].contains("\n\n"),
            "{marker} must be right under #[cfg(test)]"
        );
    }
}

#[test]
fn curl_answers_are_read_and_worded() {
    let headers = "HTTP/1.1 302 Found\r\nLocation: /x\r\nContent-Length: 0\r\n\r\nHTTP/1.1 200 OK\r\ncontent-length: 1234\r\n\r\n";
    assert_eq!(content_length(headers), Some(1234));
    assert_eq!(last_status(headers), Some(200));
    assert_eq!(
        content_length("HTTP/1.1 302 Found\r\nContent-Length: 0\r\n\r\nHTTP/1.1 200 OK\r\n"),
        None
    );
    assert!(curl_failure(Some(6), None).contains("could not be found"));
    assert!(curl_failure(Some(22), Some(503)).contains("(503)"));
    assert!(curl_failure(Some(63), None).contains("larger"));
    assert!(curl_failure(Some(99), None).contains("error 99"));
}

// ---- On: the signature gate on ollama.exe ----

fn copy_as_ollama(from: &Path, dir: &TempDir) -> PathBuf {
    std::fs::create_dir_all(&dir.0).unwrap();
    let to = dir.0.join("ollama.exe");
    std::fs::copy(from, &to).unwrap();
    to
}

fn gate_check(exe: &Path, allow: bool) -> Result<bool, String> {
    let file = signature::open_locked(exe).unwrap();
    trust::check_ollama_exe(exe, &file, allow)
}

#[test]
fn on_refuses_an_unsigned_or_wrongly_signed_ollama_exe_with_a_plain_reason() {
    let dir = TempDir::new();
    let unsigned = copy_as_ollama(&std::env::current_exe().unwrap(), &dir);
    let err = gate_check(&unsigned, false).unwrap_err();
    assert!(err.contains("ollama.exe has no signature"), "{err}");
    assert!(err.contains("Allow an unsigned Ollama"), "{err}");
    // Allowed by the setting: only the unsigned one.
    assert_eq!(gate_check(&unsigned, true), Ok(true));

    let other = TempDir::new();
    let wrong = copy_as_ollama(&microsoft_signed(), &other);
    for allow in [false, true] {
        let err = gate_check(&wrong, allow).unwrap_err();
        assert!(
            err.contains("is signed by Microsoft Corporation, not by Ollama Inc."),
            "{err}"
        );
    }
    let changed = TempDir::new();
    let mut bytes = std::fs::read(microsoft_signed()).unwrap();
    let i = bytes.len() / 3;
    bytes[i] ^= 0xFF;
    std::fs::create_dir_all(&changed.0).unwrap();
    let tampered = changed.0.join("ollama.exe");
    std::fs::write(&tampered, bytes).unwrap();
    for allow in [false, true] {
        let err = gate_check(&tampered, allow).unwrap_err();
        assert!(err.contains("changed after it was signed"), "{err}");
    }
    // The pinned publisher itself passes (Microsoft pinned, as no Ollama file is available
    // here; `observatory_core::signature` has the run-by-hand test for the real one).
    let file = signature::open_locked(&wrong).unwrap();
    assert_eq!(
        trust::check_ollama_exe_with(&wrong, &file, false, MICROSOFT),
        Ok(false)
    );
}

#[test]
fn the_supervisor_never_starts_a_refused_program() {
    use super::supervisor::{Launch, LaunchSpec, Supervisor, Timing};
    let dir = TempDir::new();
    let exe = copy_as_ollama(&std::env::current_exe().unwrap(), &dir);
    // Port 9 (discard) on loopback: nothing answers, so On really tries to start the program.
    let addr: std::net::SocketAddr = "127.0.0.1:9".parse().unwrap();
    let spec = LaunchSpec::ollama_serve(exe.clone());
    let settings = Arc::new(SettingsStore::open(&dir.0).unwrap());
    let gate_settings = Arc::clone(&settings);
    let sup = Arc::new(
        Supervisor::new(
            observatory_ollama::OllamaClient::new(addr).unwrap(),
            Launch::Find(Box::new(move || Some(spec.clone()))),
            Timing::default(),
            Box::new(|_| {}),
        )
        .with_gate(Box::new(move |exe, file| {
            let allow = gate_settings
                .get()
                .is_ok_and(|s| s.local_ai_flag(super::ALLOW_UNSIGNED));
            trust::check_ollama_exe(exe, file, allow).map(|_| ())
        })),
    );
    let status = sup.start();
    assert_eq!(status.state, "failed", "{status:?}");
    assert!(
        status
            .reason
            .as_deref()
            .unwrap()
            .contains("has no signature"),
        "{status:?}"
    );
    assert_eq!(sup.child_id(), None, "nothing was started");
    // The file is not left locked.
    assert!(std::fs::OpenOptions::new().write(true).open(&exe).is_ok());
}

#[test]
fn allowing_an_unsigned_ollama_needs_the_native_confirmation_and_off_does_not() {
    use crate::permissions::service::{
        RAISE_UNSIGNED, refuse_raise_in_settings, set_allow_unsigned_ollama,
    };
    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    let store = SettingsStore::open(&dir.0).unwrap();
    let flag = |store: &SettingsStore| store.get().unwrap().local_ai_flag(super::ALLOW_UNSIGNED);

    // Declined: nothing changes.
    let scripted = Arc::new(Scripted::new(&[false, true]));
    let engine = PermissionEngine::new(scripted.clone());
    assert!(set_allow_unsigned_ollama(&engine, &store, true).is_err());
    assert!(!flag(&store));
    // Confirmed: on, and the dialog said what it allows.
    let settings = set_allow_unsigned_ollama(&engine, &store, true).unwrap();
    assert!(flag(&store));
    assert_eq!(settings["localAi"]["allowUnsigned"], true);
    let seen = scripted.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1].title, "Allow an unsigned Ollama?");
    assert!(seen[1].message.contains("no signature"));
    assert!(seen[1].message.contains("still refused"));
    // Off is a lowering: no dialog.
    set_allow_unsigned_ollama(&engine, &store, false).unwrap();
    assert!(!flag(&store));
    assert_eq!(scripted.seen.lock().unwrap().len(), 2);
    // Without a window (the self-tests) it can't be turned on at all.
    let engine = PermissionEngine::new(Arc::new(NoDialog));
    assert!(set_allow_unsigned_ollama(&engine, &store, true).is_err());
    assert!(!flag(&store));
    // settings_save can't turn it on, only off.
    let current = store.get().unwrap();
    let on = json!({"localAi": {"allowUnsigned": true}});
    assert_eq!(
        refuse_raise_in_settings(&current, on.as_object().unwrap()),
        Err(RAISE_UNSIGNED.to_owned())
    );
    let off = json!({"localAi": {"allowUnsigned": false}});
    assert_eq!(
        refuse_raise_in_settings(&current, off.as_object().unwrap()),
        Ok(())
    );
}
