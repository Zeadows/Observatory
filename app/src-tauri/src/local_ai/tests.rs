//! S8a tests: the On/Off state machine against a stand-in program, the outside-instance case
//! against the fake Ollama, job clean-up, downloads (progress, cancel, the disk check) and the
//! read-only detection. Never starts or contacts the real Ollama.
//!
//! The stand-in is this test binary run again with only [`stand_in_ollama`] (an ignored test
//! that does nothing in a normal run). `OBS_STANDIN_MODE` picks what it does:
//! - `serve`: answers `/api/version` on `OBS_STANDIN_ADDR` (the version says which
//!   `OLLAMA_HOST` it was given), `/api/ps` (nothing loaded) and nothing else;
//! - `tree`: starts a second stand-in in `silent` mode, writes its process id to
//!   `OBS_STANDIN_PIDFILE`, then serves;
//! - `exit`: ends at once with exit code 3;
//! - `chatty`: serves, and writes a line to stdout and stderr every 50 ms, ending with exit
//!   code 9 as soon as a write fails (as a program whose output pipe closed would);
//! - `app`: plays Observatory: starts a `chatty` stand-in through a [`Supervisor`] with its
//!   output going to `OBS_STANDIN_OUT`, writes its process id to `OBS_STANDIN_PIDFILE`, shuts
//!   down with "stop on close" off, and exits;
//! - `silent`: answers nothing and waits.

use super::detect::{self, Env};
use super::service::{LocalAiService, room_for};
use super::supervisor::{Launch, LaunchSpec, Status, Supervisor, Timing};
use crate::diag::fake_ollama::{
    FakeOllama, chunk_line, end_chunks, json_reply, read_request, stream_head,
};
use crate::test_support::TempDir;
use observatory_chats::SettingsStore;
use observatory_ollama::{OllamaClient, PullConfig};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MODE: &str = "OBS_STANDIN_MODE";
const ADDR: &str = "OBS_STANDIN_ADDR";
const PIDFILE: &str = "OBS_STANDIN_PIDFILE";
const OUT: &str = "OBS_STANDIN_OUT";

fn stand_in_command(mode: &str) -> Command {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(stand_in_args()).env(MODE, mode);
    c
}

fn stand_in_args() -> Vec<OsString> {
    [
        "--ignored",
        "--exact",
        "local_ai::tests::stand_in_ollama",
        "--nocapture",
        "--test-threads=1",
    ]
    .iter()
    .map(OsString::from)
    .collect()
}

fn serve_forever(addr: &str) {
    let listener = TcpListener::bind(addr).expect("the stand-in's port");
    for stream in listener.incoming() {
        let Ok(mut s) = stream else { return };
        std::thread::spawn(move || {
            let req = read_request(&mut s);
            match req.path.as_str() {
                "/api/version" => {
                    let host = std::env::var("OLLAMA_HOST").unwrap_or_default();
                    json_reply(&mut s, 200, &json!({"version": format!("standin {host}")}));
                }
                "/api/ps" => json_reply(&mut s, 200, &json!({"models": []})),
                _ => json_reply(&mut s, 404, &json!({"error": "not found"})),
            }
        });
    }
}

/// The stand-in `ollama serve` (see the module docs). Does nothing in a normal test run.
#[test]
#[ignore = "run only as the stand-in program by the Local AI tests"]
fn stand_in_ollama() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    match mode.as_str() {
        "serve" => serve_forever(&std::env::var(ADDR).unwrap()),
        "tree" => {
            // Never waited for: it must end with the job, not because this one waits.
            #[allow(clippy::zombie_processes)]
            let child = stand_in_command("silent")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(0x0800_0000)
                .spawn()
                .unwrap();
            std::fs::write(std::env::var(PIDFILE).unwrap(), child.id().to_string()).unwrap();
            serve_forever(&std::env::var(ADDR).unwrap());
        }
        "exit" => std::process::exit(3),
        "mark-exit" => {
            // Tells the fake at ADDR it is ending and waits for its reply, then ends at once,
            // so the fake knows before this process is gone, never after.
            use std::io::{Read, Write};
            if let Ok(mut s) = TcpStream::connect(std::env::var(ADDR).unwrap()) {
                let _ = s.write_all(b"GET /mark HTTP/1.1\r\nHost: stand-in\r\n\r\n");
                let _ = s.flush();
                let mut answer = [0u8; 256];
                let _ = s.read(&mut answer);
            }
            std::process::exit(3)
        }
        "chatty" => {
            std::thread::spawn(|| {
                use std::io::Write;
                loop {
                    let out = writeln!(std::io::stdout(), "level=INFO chatty line")
                        .and_then(|()| std::io::stdout().flush());
                    let err = writeln!(std::io::stderr(), "level=WARN chatty warning");
                    if out.is_err() || err.is_err() {
                        std::process::exit(9);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
            serve_forever(&std::env::var(ADDR).unwrap());
        }
        "app" => {
            let addr: SocketAddr = std::env::var(ADDR).unwrap().parse().unwrap();
            let out = PathBuf::from(std::env::var(OUT).unwrap());
            let spec = spec("chatty", addr, None).with_output(Some(out));
            let (sup, _) = supervisor(addr, launch_of(spec), fast());
            sup.start();
            assert_eq!(sup.settle(Duration::from_secs(20)).state, "on");
            let pid = sup.child_id().unwrap();
            std::fs::write(std::env::var(PIDFILE).unwrap(), pid.to_string()).unwrap();
            assert_eq!(sup.shutdown(false), "left running");
            std::process::exit(0);
        }
        _ => std::thread::sleep(Duration::from_secs(120)),
    }
}

/// A loopback address nothing listens on (yet).
/// A free loopback port for a stand-in server, taken in sequence from below Windows' dynamic range
/// (49152 and up). A port from `bind(":0")` is released before the stand-in binds it, and in a
/// full test run another test's `bind(":0")` could be handed the same port in between; the
/// supervisor would then (rightly) find "something already answering" and start nothing. Ports
/// here are never handed out for `:0`, and each one is used once per test process.
fn free_addr() -> SocketAddr {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let base = 20_000 + std::process::id() % 20_000;
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let port = u16::try_from(base + n % 9_000).expect("below 49152");
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) {
            return listener.local_addr().unwrap();
        }
    }
}

fn spec(mode: &str, addr: SocketAddr, pidfile: Option<&Path>) -> LaunchSpec {
    let mut spec = LaunchSpec::ollama_serve(std::env::current_exe().unwrap());
    spec.args = stand_in_args();
    spec.env.push((MODE.into(), mode.into()));
    spec.env.push((ADDR.into(), addr.to_string().into()));
    if let Some(p) = pidfile {
        spec.env.push((PIDFILE.into(), p.as_os_str().to_owned()));
    }
    spec
}

fn fast() -> Timing {
    Timing {
        health_timeout: Duration::from_secs(20),
        poll: Duration::from_millis(50),
        stop_wait: Duration::from_secs(5),
        unload_timeout: Duration::from_secs(2),
    }
}

type Seen = Arc<Mutex<Vec<&'static str>>>;

fn supervisor(addr: SocketAddr, launch: Launch, timing: Timing) -> (Arc<Supervisor>, Seen) {
    let seen: Seen = Arc::default();
    let log = Arc::clone(&seen);
    let sup = Arc::new(Supervisor::new(
        OllamaClient::new(addr).unwrap(),
        launch,
        timing,
        Box::new(move |s: &Status| log.lock().unwrap().push(s.state)),
    ));
    (sup, seen)
}

fn launch_of(spec: LaunchSpec) -> Launch {
    Launch::Find(Box::new(move || Some(spec.clone())))
}

fn running(pid: u32) -> bool {
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .output()
        .expect("tasklist");
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(15);
    while !f() {
        assert!(Instant::now() < until, "timed out waiting until {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn answers(addr: SocketAddr) -> bool {
    TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
}

#[test]
fn on_starts_the_program_waits_for_it_and_off_stops_it() {
    let addr = free_addr();
    let (sup, seen) = supervisor(addr, launch_of(spec("serve", addr, None)), fast());
    assert_eq!(sup.status().state, "off", "installed but not running");

    let first = sup.start();
    assert_eq!(first.state, "starting");
    let on = sup.settle(Duration::from_secs(20));
    assert_eq!(on.state, "on", "{on:?}");
    assert_eq!(on.owner, Some("observatory"));
    // Started with OLLAMA_HOST set to loopback only.
    assert_eq!(on.version.as_deref(), Some("standin 127.0.0.1:11434"));
    let pid = sup.child_id().expect("a child");
    assert!(running(pid));
    // On again while on changes nothing.
    assert_eq!(sup.start().state, "on");
    assert_eq!(sup.child_id(), Some(pid));

    let off = sup.stop();
    assert_eq!(off.state, "off", "{off:?}");
    assert!(off.note.as_deref().unwrap().contains("was stopped"));
    assert_eq!(sup.child_id(), None);
    wait_until("the stand-in ends", || !running(pid));
    assert!(!answers(addr));
    assert_eq!(sup.status().state, "off");
    assert_eq!(
        *seen.lock().unwrap(),
        ["off", "starting", "on", "stopping", "off"],
        "every change is announced once"
    );
}

#[test]
fn an_ollama_started_outside_is_only_unloaded_never_stopped() {
    let fake = FakeOllama::start(|req, s: &mut TcpStream| match req.path.as_str() {
        "/api/version" => json_reply(s, 200, &json!({"version": "0.9.0"})),
        "/api/ps" => json_reply(
            s,
            200,
            &json!({"models": [{"name": "llama3.2:3b"}, {"name": "qwen3:8b"}]}),
        ),
        "/api/generate" => json_reply(s, 200, &json!({"done": true})),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let started = Arc::new(Mutex::new(false));
    let flag = Arc::clone(&started);
    let launch = Launch::Find(Box::new(move || {
        *flag.lock().unwrap() = true;
        None
    }));
    let (sup, _) = supervisor(fake.addr, launch, fast());
    let on = sup.start();
    assert_eq!((on.state, on.owner), ("on", Some("outside")));
    assert_eq!(on.version.as_deref(), Some("0.9.0"));
    assert!(
        !*started.lock().unwrap(),
        "nothing was looked for or started"
    );

    let off = sup.stop();
    assert_eq!(off.state, "on", "it keeps running");
    assert_eq!(off.owner, Some("outside"));
    assert_eq!(off.unloaded, 2);
    assert!(off.note.as_deref().unwrap().contains("Quit Ollama"));
    let unloads: Vec<Value> = fake
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|(p, _)| p == "/api/generate")
        .map(|(_, b)| b.clone())
        .collect();
    assert_eq!(unloads.len(), 2);
    assert!(unloads.iter().all(|b| b["keep_alive"] == 0));
    // Shutdown leaves it alone too.
    assert_eq!(sup.shutdown(true), "nothing started");
}

#[test]
fn a_program_that_ends_while_starting_fails_with_its_exit_code() {
    let addr = free_addr();
    let (sup, seen) = supervisor(addr, launch_of(spec("exit", addr, None)), fast());
    sup.start();
    let failed = sup.settle(Duration::from_secs(20));
    assert_eq!(failed.state, "failed", "{failed:?}");
    let reason = failed.reason.unwrap();
    assert!(reason.contains("stopped while starting"), "{reason}");
    assert!(reason.contains("exit code 3"), "{reason}");
    assert_eq!(sup.child_id(), None);
    assert_eq!(*seen.lock().unwrap(), ["starting", "failed"]);
    // Failed stays failed (with its reason) until On is pressed again.
    assert_eq!(sup.status().state, "failed");
}

#[test]
fn a_program_that_never_answers_is_stopped_after_the_time_limit() {
    let addr = free_addr();
    let timing = Timing {
        health_timeout: Duration::from_millis(1500),
        ..fast()
    };
    let (sup, _) = supervisor(addr, launch_of(spec("silent", addr, None)), timing);
    sup.start();
    let pid = sup.child_id().unwrap();
    let failed = sup.settle(Duration::from_secs(20));
    assert_eq!(failed.state, "failed", "{failed:?}");
    assert!(
        failed
            .reason
            .as_deref()
            .unwrap()
            .contains("did not answer within 1 seconds"),
        "{failed:?}"
    );
    wait_until("the silent stand-in is ended", || !running(pid));
}

#[test]
fn off_while_starting_ends_the_start() {
    let addr = free_addr();
    let (sup, _) = supervisor(addr, launch_of(spec("silent", addr, None)), fast());
    assert_eq!(sup.start().state, "starting");
    let pid = sup.child_id().unwrap();
    assert_eq!(sup.stop().state, "off");
    wait_until("the stand-in ends", || !running(pid));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(sup.status().state, "off", "the old waiter changed nothing");
}

#[test]
fn not_installed_and_disabled_say_why() {
    let addr = free_addr();
    let (sup, _) = supervisor(addr, Launch::Find(Box::new(|| None)), fast());
    assert_eq!(sup.status().state, "not-installed");
    let s = sup.start();
    assert_eq!(s.state, "not-installed");
    assert!(s.reason.unwrap().contains("isn't installed"));

    let (sup, _) = supervisor(addr, Launch::Disabled("No starting here."), fast());
    let s = sup.start();
    assert_eq!(s.state, "failed");
    assert_eq!(s.reason.as_deref(), Some("No starting here."));
}

#[test]
fn off_ends_the_whole_process_tree() {
    let addr = free_addr();
    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    let pidfile = dir.0.join("grandchild.pid");
    let (sup, _) = supervisor(addr, launch_of(spec("tree", addr, Some(&pidfile))), fast());
    sup.start();
    let on = sup.settle(Duration::from_secs(20));
    assert_eq!(on.state, "on", "{on:?}");
    wait_until("the grandchild's id is written", || pidfile.is_file());
    let grandchild: u32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(running(grandchild));
    let child = sup.child_id().unwrap();
    assert_eq!(sup.stop().state, "off");
    wait_until("both stand-ins end", || {
        !running(child) && !running(grandchild)
    });
}

#[test]
fn shutdown_stops_or_leaves_running_only_what_observatory_started() {
    let addr = free_addr();
    let (sup, _) = supervisor(addr, launch_of(spec("serve", addr, None)), fast());
    sup.start();
    assert_eq!(sup.settle(Duration::from_secs(20)).state, "on");
    let pid = sup.child_id().unwrap();
    assert_eq!(sup.shutdown(true), "stopped");
    wait_until("the stand-in ends", || !running(pid));

    let addr = free_addr();
    let (sup, _) = supervisor(addr, launch_of(spec("serve", addr, None)), fast());
    sup.start();
    assert_eq!(sup.settle(Duration::from_secs(20)).state, "on");
    let pid = sup.child_id().unwrap();
    assert_eq!(sup.shutdown(false), "left running");
    drop(sup);
    std::thread::sleep(Duration::from_millis(300));
    assert!(running(pid), "released: it outlives the supervisor");
    assert!(answers(addr));
    // Clean up the released stand-in.
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .status();
    wait_until("the released stand-in is cleaned up", || !running(pid));
}

#[test]
fn a_crash_after_start_shows_failed() {
    let addr = free_addr();
    let (sup, _) = supervisor(addr, launch_of(spec("serve", addr, None)), fast());
    sup.start();
    assert_eq!(sup.settle(Duration::from_secs(20)).state, "on");
    let pid = sup.child_id().unwrap();
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .status();
    wait_until("the stand-in is gone", || !running(pid));
    let s = sup.status();
    assert_eq!(s.state, "failed", "{s:?}");
    assert!(s.reason.unwrap().contains("stopped by itself"));
    // On again starts a new one.
    sup.start();
    assert_eq!(sup.settle(Duration::from_secs(20)).state, "on");
    sup.shutdown(true);
}

#[test]
fn an_ollama_that_answers_after_our_start_ended_is_not_claimed_as_ours() {
    // Another Ollama takes the port as ours ends (exit code 3). Our stand-in tells the fake
    // "ending now" and waits for its reply before it exits, so the fake answers from then on:
    // never while ours could still be starting up, and always before ours is gone. (It used
    // to answer as soon as Observatory looked for the program; on a busy PC the stand-in was
    // then often still starting one poll later and was claimed as ours: 20 failures in 30
    // runs beside a parallel test run.) The one step left to timing, from the reply to the
    // process ending, gets the production poll (250 ms) instead of the tests' 50 ms.
    let answering = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let gate = Arc::clone(&answering);
    let fake = FakeOllama::start(move |req, s: &mut TcpStream| {
        if req.path == "/mark" {
            gate.store(true, std::sync::atomic::Ordering::SeqCst);
            json_reply(s, 200, &json!({}));
            return;
        }
        match (
            req.path.as_str(),
            gate.load(std::sync::atomic::Ordering::SeqCst),
        ) {
            ("/api/version", true) => json_reply(s, 200, &json!({"version": "0.9.2"})),
            _ => json_reply(s, 503, &json!({"error": "not yet"})),
        }
    });
    let addr = fake.addr;
    let exit_spec = spec("mark-exit", addr, None);
    let launch = Launch::Find(Box::new(move || Some(exit_spec.clone())));
    let timing = Timing {
        poll: Timing::default().poll,
        ..fast()
    };
    let (sup, _) = supervisor(addr, launch, timing);
    assert_eq!(sup.start().state, "starting");
    let on = sup.settle(Duration::from_secs(20));
    assert_eq!(on.state, "on", "{on:?}");
    assert_eq!(on.owner, Some("outside"), "never claimed as Observatory's");
    assert!(
        on.note.as_deref().unwrap().contains("Another Ollama"),
        "{on:?}"
    );
    assert_eq!(sup.child_id(), None);
    assert_eq!(sup.shutdown(true), "nothing started");
}

#[test]
fn an_ollama_left_running_at_exit_outlives_observatory_and_keeps_writing_its_log() {
    let addr = free_addr();
    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    let pidfile = dir.0.join("ollama.pid");
    let out = dir.0.join("logs").join("ollama-serve.log");
    let status = stand_in_command("app")
        .env(ADDR, addr.to_string())
        .env(OUT, &out)
        .env(PIDFILE, &pidfile)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .status()
        .expect("the stand-in app");
    assert!(status.success(), "the stand-in app: {status:?}");
    let pid: u32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // Observatory (the stand-in app) is gone; Ollama keeps running, answering and writing.
    let size_then = std::fs::metadata(&out).unwrap().len();
    std::thread::sleep(Duration::from_millis(800));
    let alive = running(pid);
    let answering = answers(addr);
    let size_now = std::fs::metadata(&out).unwrap().len();
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .status();
    wait_until("the left-running stand-in is cleaned up", || !running(pid));
    assert!(alive, "it outlived Observatory");
    assert!(answering, "it still answers");
    assert!(
        size_now > size_then,
        "it still writes its output ({size_then} -> {size_now})"
    );
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("chatty line") && text.contains("chatty warning"));
}

#[test]
fn output_goes_to_its_file_and_is_emptied_at_each_start() {
    let addr = free_addr();
    let dir = TempDir::new();
    let out = dir.0.join("logs").join("ollama-serve.log");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    std::fs::write(&out, "an old run\n").unwrap();
    let spec = spec("chatty", addr, None).with_output(Some(out.clone()));
    let (sup, _) = supervisor(addr, launch_of(spec), fast());
    sup.start();
    assert_eq!(sup.settle(Duration::from_secs(20)).state, "on");
    wait_until("output arrives", || {
        std::fs::read_to_string(&out).is_ok_and(|t| t.contains("chatty line"))
    });
    assert!(
        !std::fs::read_to_string(&out)
            .unwrap()
            .contains("an old run")
    );
    assert_eq!(sup.stop().state, "off");
}

// ---- downloads ----

fn service(fake: &FakeOllama, dir: &TempDir) -> LocalAiService {
    let client = OllamaClient::new(fake.addr).unwrap();
    let (sup, _) = supervisor(fake.addr, Launch::Disabled("tests"), fast());
    let env = Env {
        home: Some(dir.0.clone()),
        ..Env::default()
    };
    LocalAiService::new(
        sup,
        client,
        Arc::new(SettingsStore::open(&dir.0).unwrap()),
        env,
    )
    .with_pull_config(PullConfig {
        first_byte_timeout: Duration::from_secs(5),
        stall_timeout: Duration::from_secs(5),
        ..PullConfig::default()
    })
}

fn pulling_ollama(finish: bool) -> FakeOllama {
    pulling_ollama_of(finish, 400)
}

/// A fake whose `/api/pull` reports a download of `total` bytes in four steps.
fn pulling_ollama_of(finish: bool, total: u64) -> FakeOllama {
    FakeOllama::start(move |req, s: &mut TcpStream| match req.path.as_str() {
        "/api/pull" => {
            stream_head(s);
            let _ = chunk_line(s, json!({"status": "pulling manifest"}));
            for i in 1..=4u64 {
                let line = json!({"status": "pulling abc", "digest": format!("sha256:{}", "a".repeat(64)), "total": total, "completed": i * (total / 4)});
                if chunk_line(s, line).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(if finish { 10 } else { 300 }));
            }
            if finish {
                let _ = chunk_line(s, json!({"status": "success"}));
                end_chunks(s);
            } else {
                std::thread::sleep(Duration::from_secs(5));
            }
        }
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

#[test]
fn a_download_reports_progress_and_completes() {
    let fake = pulling_ollama(true);
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let mut seen = Vec::new();
    let done = svc
        .pull(
            "hf.co/bartowski/Llama-3.2-3B-Instruct-GGUF:Q4_K_M",
            None,
            |p| {
                seen.push(p);
            },
        )
        .unwrap();
    assert_eq!(done["outcome"], "completed");
    assert_eq!(
        done["name"],
        "hf.co/bartowski/Llama-3.2-3B-Instruct-GGUF:Q4_K_M"
    );
    assert_eq!(seen.first().unwrap()["status"], "pulling manifest");
    let last = seen.last().unwrap();
    assert!(
        last["total"] == 400 || last["status"] == "success",
        "{seen:?}"
    );
    let bodies: Vec<Value> = fake
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|(p, _)| p == "/api/pull")
        .map(|(_, b)| b.clone())
        .collect();
    assert_eq!(bodies.len(), 1);
    assert_eq!(
        bodies[0]["model"],
        "hf.co/bartowski/Llama-3.2-3B-Instruct-GGUF:Q4_K_M"
    );
}

#[test]
fn a_download_can_be_cancelled_and_only_one_runs_at_a_time() {
    let fake = pulling_ollama(false);
    let dir = TempDir::new();
    let svc = Arc::new(service(&fake, &dir));
    assert!(!svc.cancel_pull(), "nothing to cancel yet");
    let runner = Arc::clone(&svc);
    let handle = std::thread::spawn(move || runner.pull("llama3.2:3b", None, |_| {}));
    wait_until("the download runs", || {
        fake.requests
            .lock()
            .unwrap()
            .iter()
            .any(|(p, _)| p == "/api/pull")
    });
    std::thread::sleep(Duration::from_millis(100));
    let second = svc.pull("qwen3:8b", None, |_| {}).unwrap_err();
    assert!(
        second.contains("llama3.2:3b is still downloading"),
        "{second}"
    );
    let asked = Instant::now();
    assert!(svc.cancel_pull());
    let done = handle.join().unwrap().unwrap();
    assert_eq!(done["outcome"], "cancelled");
    assert!(asked.elapsed() < Duration::from_secs(2));
    assert!(!svc.cancel_pull(), "finished: nothing running");
}

#[test]
fn bad_names_and_full_drives_are_refused_before_ollama_is_asked() {
    let fake = pulling_ollama(true);
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    for bad in ["llama3 && calc", "https://evil.example/x", "../x", ""] {
        assert!(svc.pull(bad, None, |_| {}).is_err(), "{bad}");
    }
    // More than any disk holds.
    let err = svc
        .pull("llama3.2:3b", Some(u64::MAX / 2), |_| {})
        .unwrap_err();
    assert!(err.contains("isn't enough free space"), "{err}");
    assert!(
        fake.requests.lock().unwrap().is_empty(),
        "Ollama was never asked"
    );
}

#[test]
fn a_pasted_name_too_big_for_the_drive_is_stopped_once_ollama_says_its_size() {
    // No size is known before it starts (as for a pasted name); Ollama then reports more than
    // any drive holds.
    let fake = pulling_ollama_of(false, u64::MAX / 4);
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let asked = Instant::now();
    let err = svc
        .pull("hf.co/someone/Huge-GGUF:Q8_0", None, |_| {})
        .unwrap_err();
    assert!(err.contains("isn't enough free space"), "{err}");
    assert!(
        asked.elapsed() < Duration::from_secs(3),
        "stopped at once, not after the whole download"
    );
    assert!(!svc.cancel_pull(), "nothing left running");
}

#[test]
fn room_for_keeps_a_gigabyte_spare() {
    let gb = 1_000_000_000u64;
    assert_eq!(room_for(4 * gb, 10 * gb), None);
    let msg = room_for(4 * gb, 4 * gb + 500_000_000).unwrap();
    assert!(
        msg.contains("about 4.0 GB") && msg.contains("4.5 GB free"),
        "{msg}"
    );
}

#[test]
fn the_check_reports_ollama_the_models_folder_and_no_install_button() {
    let fake = FakeOllama::start(|req, s: &mut TcpStream| match req.path.as_str() {
        "/api/version" => json_reply(s, 200, &json!({"version": "0.9.1"})),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let dir = TempDir::new();
    let check = service(&fake, &dir).check();
    assert_eq!(check["ollama"]["running"], true);
    assert_eq!(
        check["ollama"]["installed"], true,
        "it answers, so it is installed"
    );
    assert_eq!(check["ollama"]["version"], "0.9.1");
    assert_eq!(check["ollama"]["owner"], "outside");
    assert_eq!(check["models"]["source"], "default");
    assert!(
        check["models"]["drive"]
            .as_str()
            .is_some_and(|d| d.len() == 2 && d.ends_with(':')),
        "{check}"
    );
    assert!(
        check["models"]["folder"]
            .as_str()
            .unwrap()
            .ends_with(r".ollama\models")
    );
    assert!(check["models"]["freeBytes"].as_u64().unwrap() > 0);
    assert_eq!(check["canInstallOllama"], false);
    assert_eq!(check["otherApps"], json!([]));
}

// ---- detection ----

fn touch(p: &Path) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b"").unwrap();
}

fn path_of(dirs: &[PathBuf]) -> Option<OsString> {
    Some(std::env::join_paths(dirs).unwrap())
}

#[test]
fn ollama_is_found_in_its_install_folder_first_then_on_path() {
    let dir = TempDir::new();
    let lad = dir.0.join("lad");
    let on_path = dir.0.join("bin");
    touch(&on_path.join("ollama.exe"));
    let mut env = Env {
        local_app_data: Some(lad.clone()),
        path: path_of(&[PathBuf::from("."), on_path.clone()]),
        ..Env::default()
    };
    let found = detect::find_ollama(&env).unwrap();
    assert_eq!(found.by, detect::FoundBy::Path);
    // Found paths have links resolved (and, on Windows, 8.3 short names made long, as on the
    // CI runner whose temp folder is `C:\Users\RUNNER~1\…`), so compare the real paths.
    assert_eq!(
        std::fs::canonicalize(&found.exe).unwrap(),
        std::fs::canonicalize(on_path.join("ollama.exe")).unwrap()
    );

    touch(&lad.join("Programs").join("Ollama").join("ollama.exe"));
    let found = detect::find_ollama(&env).unwrap();
    assert_eq!(found.by, detect::FoundBy::InstallFolder);

    // A folder named ollama.exe, a relative PATH entry and nothing at all are not Ollama.
    env.local_app_data = None;
    std::fs::remove_file(on_path.join("ollama.exe")).unwrap();
    std::fs::create_dir_all(on_path.join("ollama.exe")).unwrap();
    assert_eq!(detect::find_ollama(&env), None);
    assert_eq!(detect::verify_exe(Path::new("ollama.exe")), None);
}

#[test]
fn the_models_folder_is_where_ollama_downloads_ollama_models_then_the_default() {
    let home = PathBuf::from(r"C:\Users\someone");
    let mut env = Env {
        home: Some(home.clone()),
        ..Env::default()
    };
    let f = detect::models_folder(&env).unwrap();
    assert_eq!(
        (f.path.clone(), f.source),
        (home.join(".ollama").join("models"), "default")
    );
    assert_eq!(f.drive().as_deref(), Some("C:"));
    env.ollama_models = Some(r"relative\models".into());
    assert_eq!(detect::models_folder(&env).unwrap().source, "default");
    env.ollama_models = Some(r"d:\models".into());
    let f = detect::models_folder(&env).unwrap();
    assert_eq!(
        (f.path.clone(), f.source),
        (PathBuf::from(r"d:\models"), "ollama-models")
    );
    assert_eq!(f.drive().as_deref(), Some("D:"));
    assert_eq!(detect::models_folder(&Env::default()), None);
}

#[test]
fn free_space_asks_the_nearest_existing_folder() {
    let dir = TempDir::new();
    assert!(detect::free_bytes(&dir.0.join("not").join("yet")).unwrap() > 0);
    assert_eq!(
        detect::free_bytes(Path::new(r"\\server\share\models")),
        None
    );
}

#[test]
fn other_local_ai_apps_are_found_by_install_path_only() {
    let dir = TempDir::new();
    let lad = dir.0.join("lad");
    let bin = dir.0.join("bin");
    let mut env = Env {
        local_app_data: Some(lad.clone()),
        home: Some(dir.0.join("home")),
        path: path_of(std::slice::from_ref(&bin)),
        ..Env::default()
    };
    assert!(detect::other_apps(&env).is_empty());
    touch(&lad.join("Programs").join("LM Studio").join("LM Studio.exe"));
    touch(&bin.join("llama-server.exe"));
    assert_eq!(detect::other_apps(&env), ["LM Studio", "llama.cpp server"]);
    env.local_app_data = None;
    std::fs::create_dir_all(dir.0.join("home").join(".lmstudio")).unwrap();
    assert_eq!(detect::other_apps(&env), ["LM Studio", "llama.cpp server"]);
}
