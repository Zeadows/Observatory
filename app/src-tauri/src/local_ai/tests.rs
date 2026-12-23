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
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// No console window for helper programs on Windows; nothing to do elsewhere (S9).
trait Quiet {
    fn quiet(&mut self) -> &mut Self;
}

impl Quiet for Command {
    fn quiet(&mut self) -> &mut Self {
        #[cfg(windows)]
        self.creation_flags(0x0800_0000);
        self
    }
}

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
                .quiet()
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
            // S9, Linux: nothing can be left running; this "Observatory" just ends (no
            // shutdown at all, as in a crash) and the kernel must end its Ollama.
            #[cfg(not(target_os = "linux"))]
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
    // S9: Linux hands out `:0` ports from 32768 up, so stay below that there.
    #[cfg(not(target_os = "linux"))]
    let base = 20_000 + std::process::id() % 20_000;
    #[cfg(target_os = "linux")]
    let base = 10_000 + std::process::id() % 13_000;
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

#[cfg(windows)]
fn running(pid: u32) -> bool {
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .quiet()
        .output()
        .expect("tasklist");
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

/// S9, Linux: running unless gone or a zombie (ended, waiting to be reaped).
#[cfg(target_os = "linux")]
fn running(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit_once(')')
            .is_some_and(|(_, rest)| !rest.trim_start().starts_with(['Z', 'X']))
    })
}

/// Ends `pid` and every process it started, at once.
fn kill_tree(pid: u32) {
    #[cfg(windows)]
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .quiet()
        .status();
    // Linux: the stand-ins Observatory starts lead their own process group.
    #[cfg(target_os = "linux")]
    // SAFETY: killpg only sends a signal.
    unsafe {
        libc::killpg(pid as libc::pid_t, libc::SIGKILL);
    }
}

/// Ends `pid` alone, at once.
fn kill_one(pid: u32) {
    #[cfg(windows)]
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .quiet()
        .status();
    #[cfg(target_os = "linux")]
    // SAFETY: kill only sends a signal.
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGKILL);
    }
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
    #[cfg(not(target_os = "linux"))]
    assert!(off.note.as_deref().unwrap().contains("Quit Ollama"));
    // S9, Linux: usually the system service; the note says how, Observatory never runs it.
    #[cfg(target_os = "linux")]
    assert!(
        off.note
            .as_deref()
            .unwrap()
            .contains("systemctl stop ollama (it may ask for your password)"),
        "{off:?}"
    );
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
    #[cfg(not(target_os = "linux"))]
    {
        assert_eq!(sup.shutdown(false), "left running");
        drop(sup);
        std::thread::sleep(Duration::from_millis(300));
        assert!(running(pid), "released: it outlives the supervisor");
        assert!(answers(addr));
        // Clean up the released stand-in.
        kill_tree(pid);
        wait_until("the released stand-in is cleaned up", || !running(pid));
    }
    // S9, Linux: it can't outlive Observatory, so "stop on close" off still stops it properly.
    #[cfg(target_os = "linux")]
    {
        assert_eq!(sup.shutdown(false), "stopped");
        wait_until("the stand-in ends", || !running(pid));
        wait_until("its port closes", || !answers(addr));
    }
}

#[test]
fn a_crash_after_start_shows_failed() {
    let addr = free_addr();
    let (sup, _) = supervisor(addr, launch_of(spec("serve", addr, None)), fast());
    sup.start();
    assert_eq!(sup.settle(Duration::from_secs(20)).state, "on");
    let pid = sup.child_id().unwrap();
    kill_one(pid);
    // On Linux /proc can show a zombie before waitid can report its exit.
    wait_until("the supervisor observes the exit", || {
        sup.status();
        sup.child_id().is_none()
    });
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
#[cfg(not(target_os = "linux"))]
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
        .quiet()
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
    kill_tree(pid);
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

/// S9, Linux: an Ollama Observatory started ends when Observatory ends, even when Observatory
/// ends without shutting down (here it just exits; a crash is the same to the kernel).
#[test]
#[cfg(target_os = "linux")]
fn an_ollama_observatory_started_ends_with_observatory_on_linux() {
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
        .status()
        .expect("the stand-in app");
    assert!(status.success(), "the stand-in app: {status:?}");
    let pid: u32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let gone = {
        let until = Instant::now() + Duration::from_secs(15);
        loop {
            if !running(pid) {
                break true;
            }
            if Instant::now() >= until {
                break false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    if !gone {
        kill_tree(pid);
    }
    assert!(
        gone,
        "the Ollama of an Observatory that ended is still running"
    );
    // The main thread can show as ended a moment before its other threads (and the port they
    // hold) are gone, so wait for the port to close too.
    wait_until("its port closes", || !answers(addr));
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
            "hf.co/example-org/Llama-3.2-3B-Instruct-GGUF:Q4_K_M",
            None,
            |p| {
                seen.push(p);
            },
        )
        .unwrap();
    assert_eq!(done["outcome"], "completed");
    assert_eq!(
        done["name"],
        "hf.co/example-org/Llama-3.2-3B-Instruct-GGUF:Q4_K_M"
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
        "hf.co/example-org/Llama-3.2-3B-Instruct-GGUF:Q4_K_M"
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
fn catalog_download_requires_a_known_size_and_a_verified_drive() {
    let fake = pulling_ollama(true);
    let dir = TempDir::new();
    let svc = service(&fake, &dir);
    let name = "hf.co/example/sample:sample-Q4_K_M.gguf";
    assert!(
        svc.pull_with_disk_check(name, None, true, |_| {})
            .unwrap_err()
            .contains("size is unknown")
    );
    assert!(
        svc.pull_with_disk_check(name, Some(u64::MAX), true, |_| {})
            .unwrap_err()
            .contains("isn't enough free space")
    );
    let client = OllamaClient::new(fake.addr).unwrap();
    let (sup, _) = supervisor(fake.addr, Launch::Disabled("tests"), fast());
    let unknown = LocalAiService::new(
        sup,
        client,
        Arc::new(SettingsStore::open(&dir.0).unwrap()),
        Env::default(),
    );
    assert!(
        unknown
            .pull_with_disk_check(name, Some(400), true, |_| {})
            .unwrap_err()
            .contains("Could not check free space")
    );
    assert!(fake.requests.lock().unwrap().is_empty());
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
    #[cfg(windows)]
    assert!(
        check["models"]["drive"]
            .as_str()
            .is_some_and(|d| d.len() == 2 && d.ends_with(':')),
        "{check}"
    );
    // S9: Linux has no drive letters.
    #[cfg(not(windows))]
    assert_eq!(check["models"]["drive"], Value::Null, "{check}");
    assert!(
        check["models"]["folder"]
            .as_str()
            .unwrap()
            .ends_with(&format!(".ollama{}models", std::path::MAIN_SEPARATOR))
    );
    assert_eq!(check["platform"], crate::diag::bridge::PLATFORM);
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
#[cfg(windows)]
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
#[cfg(windows)]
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
#[cfg(windows)]
fn free_space_asks_the_nearest_existing_folder() {
    let dir = TempDir::new();
    assert!(detect::free_bytes(&dir.0.join("not").join("yet")).unwrap() > 0);
    assert_eq!(
        detect::free_bytes(Path::new(r"\\server\share\models")),
        None
    );
}

#[test]
#[cfg(windows)]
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

// ---- S9: Linux detection ----

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::local_ai::detect::ServiceModels;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    fn program(p: &Path) {
        touch(p);
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn ollama_is_found_in_its_install_places_first_then_on_path() {
        let dir = TempDir::new();
        let usr_local = dir.0.join("usr-local").join("ollama");
        let usr = dir.0.join("usr").join("ollama");
        let on_path = dir.0.join("bin");
        program(&on_path.join("ollama"));
        let mut env = Env {
            // Windows' install folder means nothing here, even when set.
            local_app_data: Some(dir.0.join("lad")),
            path: path_of(&[PathBuf::from("."), PathBuf::from("rel"), on_path.clone()]),
            install_paths: vec![usr_local.clone(), usr.clone()],
            ..Env::default()
        };
        program(
            &dir.0
                .join("lad")
                .join("Programs")
                .join("Ollama")
                .join("ollama"),
        );
        let found = detect::find_ollama(&env).unwrap();
        assert_eq!(found.by, detect::FoundBy::Path);
        assert_eq!(found.exe, on_path.join("ollama").canonicalize().unwrap());

        program(&usr);
        let found = detect::find_ollama(&env).unwrap();
        assert_eq!(
            found,
            detect::Found {
                exe: usr.canonicalize().unwrap(),
                by: detect::FoundBy::InstallFolder
            }
        );
        program(&usr_local);
        assert_eq!(
            detect::find_ollama(&env).unwrap().exe,
            usr_local.canonicalize().unwrap()
        );

        // A link named ollama to a program with another name is not Ollama; a folder named
        // ollama, a relative path and nothing at all aren't either. Names are case-sensitive.
        env.install_paths.clear();
        std::fs::remove_file(on_path.join("ollama")).unwrap();
        program(&dir.0.join("other").join("not-ollama"));
        std::os::unix::fs::symlink(
            dir.0.join("other").join("not-ollama"),
            on_path.join("ollama"),
        )
        .unwrap();
        assert_eq!(detect::find_ollama(&env), None);
        std::fs::remove_file(on_path.join("ollama")).unwrap();
        program(&on_path.join("Ollama"));
        assert_eq!(detect::find_ollama(&env), None);
        std::fs::create_dir_all(on_path.join("ollama")).unwrap();
        assert_eq!(detect::find_ollama(&env), None);
        assert_eq!(detect::verify_exe(Path::new("ollama")), None);
        assert_eq!(detect::EXE, "ollama");
    }

    fn owner_check(exe: &Path, me: u32) -> Result<(), String> {
        let file = std::fs::File::open(exe).unwrap();
        crate::local_ai::trust::check_ollama_owner(exe, &file, me)
    }

    fn mode(p: &Path, bits: u32) {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(bits)).unwrap();
    }

    #[test]
    fn on_starts_only_an_ollama_of_root_or_this_user_that_no_one_else_can_change() {
        use crate::local_ai::trust;
        let dir = TempDir::new();
        let exe = dir.0.join("ollama");
        program(&exe);
        // SAFETY: geteuid cannot fail.
        let me = unsafe { libc::geteuid() };
        assert_eq!(owner_check(&exe, me), Ok(()));
        // The real gate says the same, and "Allow an unsigned Ollama" changes nothing.
        for allow in [false, true] {
            let file = std::fs::File::open(&exe).unwrap();
            assert_eq!(trust::check_ollama_exe(&exe, &file, allow), Ok(false));
        }
        mode(&exe, 0o700);
        assert_eq!(owner_check(&exe, me), Ok(()), "read-only to others is fine");

        let refused = |e: String, why: &str| {
            assert!(e.contains(why), "{e}");
            assert!(e.contains(trust::OWNERSHIP_RULE), "{e}");
            assert!(e.contains("ollama.com/download/linux"), "{e}");
        };
        for bits in [0o775, 0o757, 0o777, 0o4777] {
            mode(&exe, bits);
            refused(
                owner_check(&exe, me).unwrap_err(),
                "can be changed by other accounts",
            );
            let file = std::fs::File::open(&exe).unwrap();
            assert!(
                trust::check_ollama_exe(&exe, &file, true).is_err(),
                "{bits:o}"
            );
        }
        mode(&exe, 0o755);
        // Another account's program (seen as another user would see this one). Root's always
        // passes, so this only means something when the tests don't run as root.
        if me != 0 {
            refused(
                owner_check(&exe, me + 1).unwrap_err(),
                "belongs to another account",
            );
        }
        // A relative path or something that isn't a regular file is refused.
        let file = std::fs::File::open(&exe).unwrap();
        refused(
            trust::check_ollama_owner(Path::new("ollama"), &file, me).unwrap_err(),
            "is not a full path",
        );
        let folder = dir.0.join("folder");
        std::fs::create_dir_all(&folder).unwrap();
        refused(
            owner_check(&folder, me).unwrap_err(),
            "is not a regular file",
        );
    }

    #[test]
    fn the_supervisor_never_starts_a_program_others_can_change() {
        use super::super::supervisor::{Launch, LaunchSpec, Supervisor, Timing};
        let dir = TempDir::new();
        std::fs::create_dir_all(&dir.0).unwrap();
        let exe = dir.0.join("ollama");
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        mode(&exe, 0o777);
        // Port 9 (discard) on loopback: nothing answers, so On really tries to start it.
        let addr: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let spec = LaunchSpec::ollama_serve(exe.clone());
        let sup = Arc::new(
            Supervisor::new(
                OllamaClient::new(addr).unwrap(),
                Launch::Find(Box::new(move || Some(spec.clone()))),
                Timing::default(),
                Box::new(|_| {}),
            )
            .with_gate(Box::new(|exe, file| {
                crate::local_ai::trust::check_ollama_exe(exe, file, true).map(|_| ())
            })),
        );
        let status = sup.start();
        assert_eq!(status.state, "failed", "{status:?}");
        assert!(
            status
                .reason
                .as_deref()
                .unwrap()
                .contains("can be changed by other accounts"),
            "{status:?}"
        );
        assert_eq!(sup.child_id(), None, "nothing was started");
    }

    /// A script (here a wrapper that would start Ollama) can't run through its open file, so it
    /// is refused in plain words before anything is started; so is an empty or short file.
    #[test]
    fn a_script_in_ollamas_place_is_refused_before_it_is_started() {
        let dir = TempDir::new();
        std::fs::create_dir_all(&dir.0).unwrap();
        let exe = dir.0.join("ollama");
        let marker = dir.0.join("ran");
        for text in [
            format!(
                "#!/bin/sh\ntouch '{}'\nexec /usr/bin/true\n",
                marker.display()
            ),
            String::new(),
            "\u{7f}EL".to_owned(),
        ] {
            std::fs::write(&exe, &text).unwrap();
            mode(&exe, 0o755);
            let addr = free_addr();
            let spec = LaunchSpec::ollama_serve(exe.clone());
            let (sup, _) = supervisor(addr, launch_of(spec), fast());
            let status = sup.start();
            assert_eq!(status.state, "failed", "{text:?}: {status:?}");
            let reason = status.reason.as_deref().unwrap();
            assert!(reason.contains("is not a compiled program"), "{reason}");
            assert!(reason.contains(&exe.display().to_string()), "{reason}");
            assert_eq!(sup.child_id(), None, "nothing was started");
        }
        std::thread::sleep(Duration::from_millis(200));
        assert!(!marker.exists(), "the script never ran");
    }

    /// The checked file itself is what runs (through `/proc/self/fd`), under its real name.
    #[test]
    fn on_runs_the_checked_file_under_its_own_name() {
        let addr = free_addr();
        let (sup, _) = supervisor(addr, launch_of(spec("serve", addr, None)), fast());
        sup.start();
        assert_eq!(sup.settle(Duration::from_secs(20)).state, "on");
        let pid = sup.child_id().unwrap();
        let exe = std::fs::read_link(format!("/proc/{pid}/exe")).unwrap();
        assert_eq!(
            exe,
            std::env::current_exe().unwrap().canonicalize().unwrap()
        );
        let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap();
        let arg0 = cmdline.split(|b| *b == 0).next().unwrap();
        assert_eq!(
            Path::new(std::ffi::OsStr::from_bytes(arg0)),
            std::env::current_exe().unwrap()
        );
        assert_eq!(sup.stop().state, "off");
    }

    #[test]
    fn the_service_unit_says_where_its_models_are_or_that_it_cannot_tell() {
        let t = |texts: &[&str]| {
            detect::service_models(&texts.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
        };
        // Ollama's install script's unit.
        let unit = "[Unit]\nDescription=Ollama Service\n\n[Service]\nExecStart=/usr/local/bin/ollama serve\nUser=ollama\nGroup=ollama\nRestart=always\nEnvironment=\"PATH=/usr/bin:/bin\"\n";
        assert_eq!(t(&[unit]), ServiceModels::Default);
        // A drop-in (systemctl edit ollama) sets the folder; the last one wins.
        let drop_in = "[Service]\nEnvironment=\"OLLAMA_MODELS=/data/first\"\nEnvironment=\"OLLAMA_HOST=0.0.0.0\" \"OLLAMA_MODELS=/data/my models\"\n";
        assert_eq!(
            t(&[unit, drop_in]),
            ServiceModels::Set(PathBuf::from("/data/my models"))
        );
        assert_eq!(
            t(&[unit, "Environment=OLLAMA_MODELS=/srv/m"]),
            ServiceModels::Set(PathBuf::from("/srv/m"))
        );
        // Can't tell: a relative folder, an EnvironmentFile (never read) or another user.
        assert_eq!(
            t(&[unit, "Environment=OLLAMA_MODELS=models"]),
            ServiceModels::Unknown
        );
        assert_eq!(
            t(&[unit, "EnvironmentFile=/etc/ollama.env"]),
            ServiceModels::Unknown
        );
        assert_eq!(t(&["[Service]\nUser=sam\n"]), ServiceModels::Unknown);
        // No user line: root's default is not the service's, but the script always sets one;
        // an empty unit is read as the default service user.
        assert_eq!(t(&[""]), ServiceModels::Default);
    }

    #[test]
    fn the_models_folder_is_the_services_unless_observatory_started_ollama() {
        let home = PathBuf::from("/home/someone");
        let mut env = Env {
            home: Some(home.clone()),
            ..Env::default()
        };
        // No service: the user's own Ollama folder, or OLLAMA_MODELS when absolute.
        let f = detect::models_folder(&env).unwrap();
        assert_eq!(
            (f.path.clone(), f.source),
            (home.join(".ollama/models"), "default")
        );
        assert_eq!(f.drive(), None);
        env.ollama_models = Some("relative/models".into());
        assert_eq!(detect::models_folder(&env).unwrap().source, "default");
        env.ollama_models = Some("/mnt/models".into());
        assert_eq!(detect::models_folder(&env).unwrap().source, "ollama-models");

        // The service is installed: its folder, unless the Ollama is Observatory's own.
        env.service = Some(ServiceModels::Default);
        let f = detect::models_folder(&env).unwrap();
        assert_eq!(
            (f.path, f.source),
            (PathBuf::from(detect::LINUX_SERVICE_MODELS), "service")
        );
        assert_eq!(
            detect::models_folder_for(&env, true).unwrap().source,
            "ollama-models"
        );
        env.service = Some(ServiceModels::Set(PathBuf::from("/data/m")));
        let f = detect::models_folder(&env).unwrap();
        assert_eq!(
            (f.path, f.source),
            (PathBuf::from("/data/m"), "service-ollama-models")
        );
        // Honest when it can't tell.
        env.service = Some(ServiceModels::Unknown);
        assert_eq!(detect::models_folder(&env), None);
        assert!(detect::models_folder_for(&env, true).is_some());
    }

    #[test]
    fn free_space_asks_the_nearest_existing_folder() {
        let dir = TempDir::new();
        std::fs::create_dir_all(&dir.0).unwrap();
        assert!(detect::free_bytes(&dir.0.join("not").join("yet")).unwrap() > 0);
        assert!(detect::free_bytes(Path::new("/")).unwrap() > 0);
    }

    #[test]
    fn other_local_ai_apps_are_found_by_install_path_only() {
        let dir = TempDir::new();
        let bin = dir.0.join("bin");
        let env = Env {
            local_app_data: Some(dir.0.join("lad")),
            home: Some(dir.0.join("home")),
            path: path_of(std::slice::from_ref(&bin)),
            ..Env::default()
        };
        // Windows' LM Studio program means nothing here.
        touch(
            &dir.0
                .join("lad")
                .join("Programs")
                .join("LM Studio")
                .join("LM Studio.exe"),
        );
        touch(&bin.join("llama-server.exe"));
        assert!(detect::other_apps(&env).is_empty());
        touch(&bin.join("llama-server"));
        std::fs::create_dir_all(dir.0.join("home").join(".lmstudio")).unwrap();
        assert_eq!(detect::other_apps(&env), ["LM Studio", "llama.cpp server"]);
    }
}

/// Observatory is local-only: the Ollama it starts listens on this PC only and has Ollama's
/// cloud features (remote inference and web search) switched off.
#[test]
fn the_ollama_observatory_starts_is_loopback_only_with_cloud_features_off() {
    let spec = super::supervisor::LaunchSpec::ollama_serve("ollama".into());
    let has = |key: &str, value: &str| spec.env.iter().any(|(k, v)| k == key && v == value);
    assert!(has("OLLAMA_HOST", "127.0.0.1:11434"));
    assert!(has("OLLAMA_NO_CLOUD", "1"));
}
