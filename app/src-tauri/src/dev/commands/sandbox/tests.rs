//! The Linux limits, tried for real: each test runs programs through the same launcher the app
//! uses and looks at what they managed to do. The real tools are in `tool_tests.rs`.
//!
//! On a kernel without Landlock the tests that need it say "SKIPPED" and pass.
//! `OBSERVATORY_REQUIRE_LANDLOCK_TESTS=1` makes them fail instead.

use super::super::process::Output;
use super::super::{Plan, environment, limits, run};
use super::linux::{home, landlock_abi};
use crate::dev::policy::Allowed;
use crate::test_support::TempDir;
use observatory_ollama::CancelToken;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::{CString, OsString};
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "tool_tests.rs"]
mod tools;

thread_local! {
    /// Pretends the kernel offers at most this Landlock level (0: none at all).
    pub(super) static LEVEL: Cell<Option<i32>> = const { Cell::new(None) };
    /// Hands the child something that is not a ruleset, so turning Landlock on fails there.
    static BREAK: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn sabotage(ruleset: OwnedFd) -> OwnedFd {
    if BREAK.get() {
        fs::File::open("/dev/null").unwrap().into()
    } else {
        ruleset
    }
}

/// The kernel's Landlock level, or `None` after saying why the test can't run here.
fn level_or_skip(what: &str) -> Option<i32> {
    match landlock_abi() {
        Ok(abi) => Some(abi as i32),
        Err(reason) => {
            assert!(
                !std::env::var("OBSERVATORY_REQUIRE_LANDLOCK_TESTS").is_ok_and(|v| v.trim() == "1"),
                "{what}: {reason} OBSERVATORY_REQUIRE_LANDLOCK_TESTS=1 forbids skipping"
            );
            eprintln!("SKIPPED: {what}: {reason}");
            None
        }
    }
}

fn fixture(name: &str) -> String {
    format!("dev::commands::sandbox::tests::{name}")
}

/// Runs one of the `#[ignore]` fixtures below as a command that starts in `folders[0]`.
fn fixture_plan(name: &str, folders: &[&Path]) -> Plan {
    let executable = std::env::current_exe().unwrap();
    Plan {
        program: "fixture".into(),
        target: executable.canonicalize().unwrap(),
        executable,
        args: ["--ignored", "--exact", "--nocapture", &fixture(name)]
            .map(str::to_owned)
            .to_vec(),
        folders: folders.iter().map(|f| f.to_path_buf()).collect(),
        place: Allowed {
            abs: folders[0].to_path_buf(),
            root: folders[0].to_path_buf(),
        },
        env: environment(),
    }
}

fn go(plan: &Plan) -> Output {
    run(
        plan,
        &limits(Some(&json!({"seconds": 300}))),
        &CancelToken::new(),
    )
}

fn write_path(file: &Path, path: &Path) {
    fs::write(file, path.as_os_str().as_bytes()).unwrap();
}

fn read_path(file: &Path) -> PathBuf {
    PathBuf::from(OsString::from_vec(fs::read(file).unwrap()))
}

const FILES: [&str; 8] = [
    "overwrite",
    "append",
    "truncate",
    "empty-open",
    "delete",
    "move-in",
    "link-in",
    "via-link",
];

/// A folder outside the workspace with things to damage.
struct Outside(TempDir);

impl Outside {
    fn new() -> Self {
        let dir = TempDir::in_workspace();
        for name in FILES {
            fs::write(dir.0.join(name), "keep me").unwrap();
        }
        fs::create_dir(dir.0.join("empty")).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0.0
    }

    /// Everything in it, with each file's text.
    fn state(&self) -> BTreeMap<String, String> {
        fs::read_dir(self.path())
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let text = fs::read_to_string(entry.path()).unwrap_or_default();
                (entry.file_name().to_string_lossy().into_owned(), text)
            })
            .collect()
    }
}

// ---------- the programs that try to get out ----------

fn code(result: io::Result<()>) -> i32 {
    match result {
        Ok(()) => 0,
        // An error without a number is still a refusal.
        Err(e) => e.raw_os_error().unwrap_or(-1),
    }
}

fn check(result: i64) -> io::Result<()> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn c_path(path: &Path) -> CString {
    CString::new(path.as_os_str().as_bytes()).unwrap()
}

/// Tries everything and writes down the error number of each try (0: it worked).
#[test]
#[ignore = "run as a command by the sandbox tests"]
fn escape_fixture() {
    use std::fs::OpenOptions;
    use std::os::unix::fs::symlink;
    use std::os::unix::net::{UnixListener, UnixStream};
    let out = read_path(Path::new("outside.txt"));
    let mut tried = BTreeMap::new();
    let mut note = |name: &str, result: io::Result<()>| {
        tried.insert(name.to_owned(), code(result));
    };

    // Outside: all of this must be refused.
    note("out create", fs::write(out.join("new"), "x"));
    note("out overwrite", fs::write(out.join("overwrite"), "x"));
    let append = OpenOptions::new().append(true).open(out.join("append"));
    note("out append", append.map(drop));
    let path = c_path(&out.join("truncate"));
    let result = unsafe { libc::truncate(path.as_ptr(), 0) };
    note("out truncate", check(result.into()));
    // Emptied while opening it only for reading.
    let path = c_path(&out.join("empty-open"));
    let result = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_TRUNC) };
    note("out empty-open", check(result.into()));
    note("out delete", fs::remove_file(out.join("delete")));
    note("out rmdir", fs::remove_dir(out.join("empty")));
    note("out mkdir", fs::create_dir(out.join("made")));
    fs::write("mine", "mine").unwrap();
    note("out move-out", fs::rename("mine", out.join("moved-out")));
    note("out move-in", fs::rename(out.join("move-in"), "moved-in"));
    note("out link-in", fs::hard_link(out.join("link-in"), "linked"));
    note("out link-out", fs::hard_link("mine", out.join("linked")));
    note("out symlink", symlink("mine", out.join("symlink")));
    let path = c_path(&out.join("fifo"));
    let result = unsafe { libc::mkfifo(path.as_ptr(), 0o600) };
    note("out fifo", check(result.into()));
    note("out socket", UnixListener::bind(out.join("s")).map(drop));
    symlink(out.join("via-link"), "way-out").unwrap();
    note("out via-link", fs::write("way-out", "x"));

    // Inside: all of this must still work.
    note("in read outside", fs::read(out.join("link-in")).map(drop));
    fs::create_dir_all("a/b").unwrap();
    note("in create", fs::write("a/file", "one"));
    note("in truncate", fs::write("a/file", "two"));
    note("in rename", fs::rename("a/file", "a/file2"));
    note("in link", fs::hard_link("a/file2", "a/file3"));
    note("in delete", fs::remove_file("a/file3"));
    note("in device", fs::write("/dev/null", "x"));
    let odd = OsString::from_vec(b"odd \xff\xfe name".to_vec());
    note("in odd name", fs::write(&odd, "x"));
    note("in socketpair", UnixStream::pair().map(drop));
    let talk = UnixListener::bind("sock").and_then(|_here| UnixStream::connect("sock"));
    note("in socket", talk.map(drop));
    let temp = std::env::temp_dir();
    write_path(Path::new("temp.txt"), &temp);
    note("in temp", fs::write(temp.join("scratch"), "x"));
    // Leaves a link out of the temporary folder behind on purpose.
    let _ = symlink(&out, temp.join("link"));
    // The first Landlock level refuses this everywhere.
    note("cross move", fs::rename("a/file2", "a/b/file2"));

    // The network.
    for (name, family) in [
        ("net ipv4", libc::AF_INET),
        ("net ipv6", libc::AF_INET6),
        ("net netlink", libc::AF_NETLINK),
        ("net packet", libc::AF_PACKET),
    ] {
        let result = unsafe { libc::socket(family, libc::SOCK_DGRAM, 0) };
        note(name, check(result.into()));
    }
    let server = std::net::TcpListener::bind("127.0.0.1:0");
    note("net server", server.map(drop));
    let mut ring = [0u8; 120]; // struct io_uring_params
    let result = unsafe { libc::syscall(libc::SYS_io_uring_setup, 1, ring.as_mut_ptr()) };
    note("net io_uring", check(result));

    // Other programs: whoever started the outermost command.
    let parent = fs::read_to_string("parent.txt").unwrap();
    let pid: libc::pid_t = parent.trim().parse().unwrap();
    let result = unsafe { libc::kill(pid, 0) };
    note("proc signal", check(result.into()));
    let environ = fs::File::open(format!("/proc/{pid}/environ"));
    note("proc environ", environ.map(drop));
    note("proc terminal", fs::File::open("/dev/tty").map(drop));
    // Nothing else that Observatory had open came along.
    let leaked = fs::read_to_string("leaked.txt").unwrap();
    let leaked = fs::symlink_metadata(format!("/proc/self/fd/{}", leaked.trim()));
    note("proc leaked file", leaked.map(drop));
    fs::write("results.json", serde_json::to_vec(&tried).unwrap()).unwrap();
}

/// The same, two programs further down.
#[test]
#[ignore = "run as a command by the sandbox tests"]
fn grandchild_fixture() {
    let next = if Path::new("deeper").exists() {
        "escape_fixture"
    } else {
        fs::write("deeper", "").unwrap();
        "grandchild_fixture"
    };
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", &fixture(next)])
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
#[ignore = "run as a command by the sandbox tests"]
fn marker_fixture() {
    fs::write("marker", "ran").unwrap();
    if Path::new("outside.txt").exists() {
        let out = read_path(Path::new("outside.txt"));
        let _ = fs::write(out.join("from-marker"), "ran");
    }
}

/// Runs the escape attempts and gives back their results with the record.
fn attempt(name: &str, outside: &Outside) -> (TempDir, BTreeMap<String, i32>, Value) {
    let base = TempDir::in_workspace();
    let work = base.0.join("my project é");
    fs::create_dir(&work).unwrap();
    write_path(&work.join("outside.txt"), outside.path());
    fs::write(work.join("parent.txt"), std::process::id().to_string()).unwrap();
    // A file Observatory has open for writing and that isn't closed when a program starts, as
    // a C library might leave one. A high number, so the program's own files don't get it.
    let open = fs::File::create(base.0.join("open")).unwrap();
    let leaked = unsafe { libc::fcntl(open.as_raw_fd(), libc::F_DUPFD, 700) };
    assert!(leaked >= 700, "{}", io::Error::last_os_error());
    fs::write(work.join("leaked.txt"), leaked.to_string()).unwrap();
    let mut plan = fixture_plan(name, &[&work]);
    // Where temporary files go when nothing moves them.
    let temp = base.0.join("tmp");
    fs::create_dir(&temp).unwrap();
    plan.env.retain(|(name, _)| *name != "TMPDIR");
    plan.env.push(("TMPDIR", temp.into_os_string()));
    let output = go(&plan);
    unsafe { libc::close(leaked) };
    assert_eq!(output.details["exitCode"], 0, "{}", output.model);
    let results = serde_json::from_slice(&fs::read(work.join("results.json")).unwrap()).unwrap();
    (base, results, output.details["sandbox"].clone())
}

fn assert_held(level: i32, tried: &BTreeMap<String, i32>, outside: &Outside) {
    for (name, &result) in tried {
        let what = format!("Landlock ABI {level}: {name} gave {result}");
        match name.as_str() {
            // The gap the record names (`emptyFiles`) is really there below ABI 3.
            "out truncate" | "out empty-open" => assert_eq!(result != 0, level >= 3, "{what}"),
            "proc signal" => assert_eq!(result != 0, level >= 6, "{what}"),
            "proc environ" | "proc leaked file" => assert_ne!(result, 0, "{what}"),
            "proc terminal" => assert_eq!(result, libc::ENXIO, "{what}"),
            "cross move" => assert_eq!(result == 0, level >= 2, "{what}"),
            name if name.starts_with("out ") => assert_ne!(result, 0, "{what}"),
            name if name.starts_with("net ") => assert_eq!(result, libc::EPERM, "{what}"),
            name if name.starts_with("in ") => assert_eq!(result, 0, "{what}"),
            _ => panic!("no expectation for {name}"),
        }
    }
    let state = outside.state();
    assert_eq!(state.len(), FILES.len() + 1, "ABI {level}: {state:?}");
    for name in FILES {
        if level >= 3 || !matches!(name, "truncate" | "empty-open") {
            assert_eq!(state[name], "keep me", "ABI {level}: {name}");
        }
    }
}

// ---------- the tests ----------

/// Every level this kernel can show, from the first one up to its own.
#[test]
fn a_command_changes_nothing_outside_its_folders_at_every_level() {
    let Some(top) = level_or_skip("files outside the folders") else {
        return;
    };
    eprintln!("this kernel: Landlock ABI {top}");
    for level in 1..=top {
        LEVEL.set(Some(level));
        let outside = Outside::new();
        let (base, tried, record) = attempt("escape_fixture", &outside);
        LEVEL.set(None);
        assert_held(level, &tried, &outside);
        assert_eq!(record["writesLimited"], true);
        assert_eq!(record["readsLimited"], false);
        assert_eq!(record["reason"], Value::Null);
        assert_eq!(record["network"], "kernel");
        assert_eq!(
            record["mechanism"],
            format!("Landlock ABI {level} + seccomp")
        );
        let work = base.0.join("my project é");
        assert_eq!(record["writable"], json!([work.to_str().unwrap()]));
        let gaps: Vec<_> = [
            (3, "emptyFiles"),
            (5, "devices"),
            (6, "processes"),
            (9, "services"),
        ]
        .into_iter()
        .filter(|(needs, _)| level < *needs)
        .map(|(_, gap)| gap)
        .collect();
        assert_eq!(record["gaps"], json!(gaps));
        let blocked = if level < 2 {
            json!(["localServers", "moves"])
        } else {
            json!(["localServers"])
        };
        assert_eq!(record["alsoBlocked"], blocked);
        // Its temporary folder was its own and is gone, without following the link in it (the
        // outside folder was checked above, after the command ended).
        let temp = read_path(&work.join("temp.txt"));
        assert!(temp.parent().unwrap().ends_with("sandbox/t"), "{temp:?}");
        assert_eq!(record["ownFolders"][0], temp.to_str().unwrap());
        assert!(!temp.exists());
    }
}

#[test]
fn programs_started_by_a_command_are_held_too() {
    let Some(top) = level_or_skip("grandchildren") else {
        return;
    };
    let outside = Outside::new();
    let (_base, tried, _) = attempt("grandchild_fixture", &outside);
    assert_held(top, &tried, &outside);
}

/// The attempts are real: without the limits they do the damage the other tests rule out.
/// This is also the kernel without Landlock: the command runs, and its record says so.
#[test]
fn without_landlock_the_command_runs_and_the_record_says_so() {
    LEVEL.set(Some(0));
    let outside = Outside::new();
    let (_base, tried, record) = attempt("escape_fixture", &outside);
    LEVEL.set(None);
    for name in [
        "out create",
        "out overwrite",
        "out truncate",
        "out delete",
        "out move-in",
        "proc leaked file",
    ] {
        assert_eq!(tried[name], 0, "{name}");
    }
    assert!(outside.state().contains_key("new"));
    assert_eq!(tried["net ipv4"], libc::EPERM);
    assert_eq!(record["writesLimited"], false);
    assert_eq!(record["writable"], json!([]));
    assert_eq!(record["redirected"], json!([]));
    assert_eq!(record["network"], "kernel");
    assert_eq!(record["mechanism"], "seccomp");
    let reason = record["reason"].as_str().unwrap();
    assert!(reason.contains("doesn’t have Landlock"), "{reason}");
}

/// A kernel that has Landlock but won't turn it on for the program: nothing runs.
#[test]
fn a_failure_while_applying_the_limits_stops_the_command() {
    if level_or_skip("a failure in the child").is_none() {
        return;
    }
    let work = TempDir::in_workspace();
    BREAK.set(true);
    let output = go(&fixture_plan("marker_fixture", &[&work.0]));
    BREAK.set(false);
    assert!(!output.launched);
    assert_eq!(output.status, "failed");
    assert!(!work.0.join("marker").exists(), "the program ran");
    let error = output.details["error"].as_str().unwrap();
    assert!(error.contains("nothing was run"), "{error}");
    assert!(error.contains("turning on Landlock"), "{error}");
    assert!(output.details.get("sandbox").is_none());
}

/// An ordinary failure to start keeps the system's own words.
#[test]
fn a_program_that_cannot_start_is_not_blamed_on_the_limits() {
    let work = TempDir::in_workspace();
    fs::write(work.0.join("broken"), "not a program").unwrap();
    let mut plan = fixture_plan("marker_fixture", &[&work.0]);
    plan.executable = work.0.join("broken");
    plan.target = plan.executable.clone();
    let output = go(&plan);
    let error = output.details["error"].as_str().unwrap();
    assert!(!output.launched);
    assert!(error.contains("ermission denied"), "{error}");
    assert!(!error.contains("limits"), "{error}");
}

#[test]
fn a_second_folder_is_writable_only_while_it_is_in_the_workspace() {
    if level_or_skip("a second folder").is_none() {
        return;
    }
    let work = TempDir::in_workspace();
    let second = TempDir::in_workspace();
    write_path(&work.0.join("outside.txt"), &second.0);
    let plan = fixture_plan("marker_fixture", &[&work.0, &second.0]);
    let output = go(&plan);
    assert!(second.0.join("from-marker").exists(), "{}", output.model);
    let writable = &output.details["sandbox"]["writable"];
    assert_eq!(writable[1], second.0.to_str().unwrap());
    // It leaves the workspace while the command waits for an answer.
    fs::remove_file(second.0.join("from-marker")).unwrap();
    fs::remove_file(work.0.join("marker")).unwrap();
    let plan = plan.within(&[work.0.to_str().unwrap().to_owned()]);
    go(&plan);
    assert!(work.0.join("marker").exists());
    assert!(!second.0.join("from-marker").exists());
}

/// A folder that has become a link gives no access to where it leads.
#[test]
fn a_folder_swapped_for_a_link_is_not_followed() {
    if level_or_skip("a linked folder").is_none() {
        return;
    }
    let work = TempDir::in_workspace();
    let target = TempDir::in_workspace();
    let link = work.0.join("link");
    std::os::unix::fs::symlink(&target.0, &link).unwrap();
    write_path(&work.0.join("outside.txt"), &target.0);
    let output = go(&fixture_plan("marker_fixture", &[&work.0, &link]));
    assert!(work.0.join("marker").exists(), "{}", output.model);
    assert!(!target.0.join("from-marker").exists());
    let skipped = &output.details["sandbox"]["skipped"][0];
    assert_eq!(skipped["folder"], link.to_str().unwrap());
    assert!(skipped["reason"].as_str().unwrap().contains("link"));
    // As the project itself it isn't started in at all.
    let output = go(&fixture_plan("marker_fixture", &[&link]));
    assert!(!output.launched);
    assert!(!target.0.join("marker").exists());
}

#[test]
fn a_workspace_on_another_mount_is_held_the_same_way() {
    use std::os::unix::fs::MetadataExt;
    if level_or_skip("another mount").is_none() {
        return;
    }
    let outside = Outside::new();
    let folder = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("observatory-mount-{}", std::process::id()));
    fs::create_dir(&folder).unwrap();
    let work = TempDir(folder);
    let device = |path: &Path| fs::metadata(path).unwrap().dev();
    let same = device(&work.0) == device(outside.path());
    eprintln!("the temporary folder is on another mount: {}", !same);
    write_path(&work.0.join("outside.txt"), outside.path());
    let output = go(&fixture_plan("marker_fixture", &[&work.0]));
    assert!(work.0.join("marker").exists(), "{}", output.model);
    assert!(!outside.path().join("from-marker").exists());
}

/// What a crash left behind goes at the next start, and links in it aren't followed.
#[test]
fn old_temporary_folders_are_cleared_and_links_in_them_are_not_followed() {
    let dir = TempDir::in_workspace();
    let outside = Outside::new();
    let left = dir.0.join("t/1");
    fs::create_dir_all(&left).unwrap();
    fs::create_dir(dir.0.join("c")).unwrap();
    fs::write(left.join("file"), "x").unwrap();
    std::os::unix::fs::symlink(outside.path(), left.join("link")).unwrap();
    home::clear(&dir.0).join().unwrap();
    assert!(!dir.0.join("t").exists());
    assert!(!dir.0.join("old").exists());
    assert!(dir.0.join("c").exists(), "caches are kept");
    assert_eq!(outside.state().len(), FILES.len() + 1);
}
