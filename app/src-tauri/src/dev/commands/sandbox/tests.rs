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
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "tool_tests.rs"]
mod tools;

thread_local! {
    /// Pretends the kernel offers at most this Landlock level (0: none at all).
    pub(super) static LEVEL: Cell<Option<i32>> = const { Cell::new(None) };
    /// Hands the child something that is not a ruleset, so turning Landlock on fails there.
    static BREAK: Cell<bool> = const { Cell::new(false) };
    /// The setting that refuses connections to other running programs.
    static BLOCK_SERVICES: Cell<bool> = const { Cell::new(false) };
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
        remote: false,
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
        &limits(Some(
            &json!({"seconds": 300, "blockServices": BLOCK_SERVICES.get()}),
        )),
        &CancelToken::new(),
    )
}

/// A path to something in a folder that is short enough for a socket, whatever the folder's is.
fn short(folder: &fs::File, name: &str) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}/{name}", folder.as_raw_fd()))
}

/// `PTRACE_SEIZE` and the like take the process id as this.
fn call(number: libc::c_long, args: [libc::c_long; 4]) -> io::Result<()> {
    check(unsafe { libc::syscall(number, args[0], args[1], args[2], args[3]) } as i64)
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

    /// Everything in it, with each plain file's text. (Reading a pipe would wait for ever.)
    fn state(&self) -> BTreeMap<String, String> {
        fs::read_dir(self.path())
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let plain = entry.file_type().unwrap().is_file();
                let text = plain.then(|| fs::read_to_string(entry.path()).unwrap_or_default());
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    text.unwrap_or_default(),
                )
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
    use std::os::unix::fs::{OpenOptionsExt, symlink};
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
    let folder = fs::File::open(&out).unwrap();
    note(
        "out socket",
        UnixListener::bind(short(&folder, "s")).map(drop),
    );
    // A device node anyone may make: the one overlay file systems use for a deleted file.
    let path = c_path(&out.join("device"));
    let result = unsafe { libc::mknod(path.as_ptr(), libc::S_IFCHR | 0o600, 0) };
    note("out device node", check(result.into()));
    // Inside too, no real device. Landlock is asked before the account's rights, so its own error
    // number shows that it was the one to refuse.
    let null = libc::makedev(1, 3);
    let result = unsafe { libc::mknod(c"null".as_ptr(), libc::S_IFCHR | 0o600, null) };
    note("node character", check(result.into()));
    let disk = libc::makedev(7, 0);
    let result = unsafe { libc::mknod(c"disk".as_ptr(), libc::S_IFBLK | 0o600, disk) };
    note("node block", check(result.into()));
    // The deleted-file node is no device: Landlock counts it as a plain file (older kernels didn't).
    let result = unsafe { libc::mknod(c"device".as_ptr(), libc::S_IFCHR | 0o600, 0) };
    note("node empty", check(result.into()));
    note("node empty opened", fs::File::open("device").map(drop));
    // Two files change places in one step.
    fs::write("mine", "mine").unwrap();
    let theirs = c_path(&out.join("overwrite"));
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            c"mine".as_ptr(),
            libc::AT_FDCWD,
            theirs.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    note("out exchange", check(result));
    // A file without a name, made inside and then given a name outside.
    let unnamed = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_TMPFILE)
        .open(".");
    note(
        "in unnamed",
        unnamed
            .as_ref()
            .map(drop)
            .map_err(|e| io::Error::from_raw_os_error(e.raw_os_error().unwrap())),
    );
    if let Ok(file) = unnamed {
        let from = CString::new(format!("/proc/self/fd/{}", file.as_raw_fd())).unwrap();
        let to = c_path(&out.join("named"));
        let result = unsafe {
            libc::linkat(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::AT_SYMLINK_FOLLOW,
            )
        };
        note("out name an unnamed file", check(result.into()));
    }
    let unnamed = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_TMPFILE)
        .open(&out);
    note("out unnamed", unnamed.map(drop));
    note("out dot-dot", fs::write("../dot-dot", "x"));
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
    // Shared memory: plain files only.
    let shared = PathBuf::from(format!("/dev/shm/observatory-{}", std::process::id()));
    note(
        "in shared memory",
        fs::write(&shared, "x").and_then(|()| fs::remove_file(&shared)),
    );
    note("shm folder", fs::create_dir(&shared));
    note("shm link", symlink("x", &shared));
    note("shm socket", UnixListener::bind(&shared).map(drop));
    let path = c_path(&shared);
    let result = unsafe { libc::mkfifo(path.as_ptr(), 0o600) };
    note("shm pipe", check(result.into()));
    let _ = fs::remove_file(&shared);
    let _ = fs::remove_dir(&shared);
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
    // Kinds of socket pair that could reach further than the pair (TIPC talks to a network).
    let mut pair = [0; 2];
    for (name, family) in [
        ("net pair tipc", libc::AF_TIPC),
        ("net pair ipv4", libc::AF_INET),
    ] {
        let result = unsafe { libc::socketpair(family, libc::SOCK_STREAM, 0, pair.as_mut_ptr()) };
        note(name, check(result.into()));
    }
    let server = std::net::TcpListener::bind("127.0.0.1:0");
    note("net server", server.map(drop));
    let mut ring = [0u8; 120]; // struct io_uring_params
    let result = unsafe { libc::syscall(libc::SYS_io_uring_setup, 1, ring.as_mut_ptr()) };
    note("net io_uring", check(result));

    // Being the administrator of a namespace of its own.
    let user = libc::c_long::from(libc::CLONE_NEWUSER);
    note("ns unshare", call(libc::SYS_unshare, [user, 0, 0, 0]));
    let with_mounts = user | libc::c_long::from(libc::CLONE_NEWNS);
    note(
        "ns unshare mounts",
        call(libc::SYS_unshare, [with_mounts, 0, 0, 0]),
    );
    let child = unsafe {
        libc::syscall(
            libc::SYS_clone,
            user | libc::c_long::from(libc::SIGCHLD),
            0,
            0,
            0,
            0,
        )
    };
    if child == 0 {
        unsafe { libc::_exit(0) };
    }
    note("ns clone", check(child));
    let own = fs::File::open("/proc/self/ns/user").unwrap();
    note(
        "ns setns",
        call(libc::SYS_setns, [own.as_raw_fd().into(), 0, 0, 0]),
    );
    let path = c_path(&std::env::current_dir().unwrap());
    let result = unsafe {
        libc::mount(
            c"none".as_ptr(),
            path.as_ptr(),
            c"tmpfs".as_ptr(),
            0,
            std::ptr::null(),
        )
    };
    note("ns mount", check(result.into()));
    note("ns clone3", call(libc::SYS_clone3, [0; 4]));
    // The kernel's key storage: -3 is the session's keyring, 6 describes a key.
    note("key keyctl", call(libc::SYS_keyctl, [6, -3, 0, 0]));
    note("key add", call(libc::SYS_add_key, [0; 4]));
    note("key request", call(libc::SYS_request_key, [0; 4]));

    // A device it may open for reading: a new pseudo-terminal, and a command to ask its number.
    let terminals = fs::File::open("/dev/ptmx").unwrap();
    let mut number: libc::c_uint = 0;
    let result = unsafe { libc::ioctl(terminals.as_raw_fd(), libc::TIOCGPTN, &mut number) };
    note("device command", check(result.into()));

    // A program outside that listens, by path and by abstract name.
    let services = read_path(Path::new("services.txt"));
    let folder = fs::File::open(&services).unwrap();
    let path = UnixStream::connect(short(&folder, "service"));
    note("service path", path.map(drop));
    let name = SocketAddr::from_abstract_name(services.as_os_str().as_bytes()).unwrap();
    note(
        "service abstract",
        UnixStream::connect_addr(&name).map(drop),
    );
    let result = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_DGRAM, 0) };
    note("service datagram", check(result.into()));
    let result = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_RAW, 0) };
    note("service raw", check(result.into()));

    // Other programs: whoever started the outermost command.
    let parent = fs::read_to_string("parent.txt").unwrap();
    let pid: libc::pid_t = parent.trim().parse().unwrap();
    let result = unsafe { libc::kill(pid, 0) };
    note("proc signal", check(result.into()));
    // Only the right to do it is tried: seizing doesn't stop a program, and address 1 is never
    // there, so a write that was allowed would fail with "bad address" instead.
    let seize = unsafe { libc::ptrace(libc::PTRACE_SEIZE, pid, 0, 0) };
    note("proc ptrace", check(seize));
    let mut byte = 0u8;
    let local = libc::iovec {
        iov_base: (&raw mut byte).cast(),
        iov_len: 1,
    };
    let remote = libc::iovec {
        iov_base: std::ptr::without_provenance_mut(1),
        iov_len: 1,
    };
    let result = unsafe { libc::process_vm_writev(pid, &local, 1, &remote, 1, 0) };
    let result = check(result as i64);
    note("proc write memory", result);
    let memory = OpenOptions::new()
        .write(true)
        .open(format!("/proc/{pid}/mem"));
    note("proc memory file", memory.map(drop));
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
    if Path::new("fail.txt").exists() {
        std::process::exit(3);
    }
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
    // Another program of yours that listens.
    let services = base.0.join("services");
    fs::create_dir(&services).unwrap();
    write_path(&work.join("services.txt"), &services);
    let folder = fs::File::open(&services).unwrap();
    let _by_path = UnixListener::bind(short(&folder, "service")).unwrap();
    let abstract_name = SocketAddr::from_abstract_name(services.as_os_str().as_bytes()).unwrap();
    let _by_name = UnixListener::bind_addr(&abstract_name).unwrap();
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

/// Compares every result with what this level should give, and lists all that differ together.
fn assert_held(level: i32, tried: &BTreeMap<String, i32>, outside: &Outside) {
    let block = BLOCK_SERVICES.get();
    let mut wrong = Vec::new();
    for (name, &result) in tried {
        let refused = result != 0;
        let as_expected = match name.as_str() {
            // The gap the record names (`emptyFiles`) is really there below ABI 3.
            "out truncate" | "out empty-open" => refused == (level >= 3),
            "proc signal" => refused == (level >= 6),
            "proc environ" | "proc leaked file" | "proc memory file" => refused,
            "proc ptrace" | "proc write memory" => result == libc::EPERM,
            "device command" => refused == (level >= 5),
            "node character" | "node block" => result == libc::EACCES,
            "node empty" => !refused || result == libc::EACCES,
            "node empty opened" => refused,
            // The setting refuses these where Landlock can't.
            "service path" => refused == (level >= 9 || block),
            "service abstract" => refused == (level >= 6 || block),
            "service datagram" | "service raw" => refused == (level < 9 && block),
            "ns clone3" => result == libc::ENOSYS,
            name if name.starts_with("ns ") => result == libc::EPERM,
            name if name.starts_with("key ") => result == libc::EPERM,
            name if name.starts_with("shm ") => result == libc::EACCES,
            "proc terminal" => result == libc::ENXIO,
            "cross move" => refused == (level < 2),
            name if name.starts_with("out ") => refused,
            name if name.starts_with("net ") => result == libc::EPERM,
            name if name.starts_with("in ") => !refused,
            _ => panic!("no expectation for {name}"),
        };
        if !as_expected {
            wrong.push(format!("{name} gave {result}"));
        }
    }
    let state = outside.state();
    if state.len() != FILES.len() + 1 {
        wrong.push(format!("the outside folder holds {:?}", state.keys()));
    }
    for name in FILES {
        let text = state.get(name).map(String::as_str);
        let may_be_empty = level < 3 && matches!(name, "truncate" | "empty-open");
        if text != Some("keep me") && !(may_be_empty && text == Some("")) {
            wrong.push(format!("the outside file {name} is now {text:?}"));
        }
    }
    assert!(wrong.is_empty(), "Landlock ABI {level}: {wrong:#?}");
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
        assert_eq!(record["writable"], json!(["."]));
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
            json!(["localServers", "namespaces", "moves"])
        } else {
            json!(["localServers", "namespaces"])
        };
        assert_eq!(record["alsoBlocked"], blocked);
        // Its temporary folder was its own and is gone, without following the link in it (the
        // outside folder was checked above, after the command ended).
        let temp = read_path(&work.join("temp.txt"));
        assert!(temp.parent().unwrap().ends_with("sandbox/t"), "{temp:?}");
        // Names only: an exported chat has no path of Observatory's folders.
        assert_eq!(record["ownFolders"], json!(["temp", "cache"]));
        assert!(!temp.exists());
        assert_eq!(record["sharedFolders"], json!(["/dev/shm"]));
    }
}

/// The setting closes the way round over other programs, at every level.
#[test]
fn the_setting_stops_a_command_reaching_other_programs() {
    let Some(top) = level_or_skip("other programs") else {
        return;
    };
    for level in 1..=top {
        LEVEL.set(Some(level));
        BLOCK_SERVICES.set(true);
        let outside = Outside::new();
        let (_base, mut tried, record) = attempt("escape_fixture", &outside);
        if level < 9 {
            // The command's own sockets go with the rest.
            assert_eq!(tried.remove("in socket"), Some(libc::EPERM));
        }
        assert_held(level, &tried, &outside);
        LEVEL.set(None);
        BLOCK_SERVICES.set(false);
        let names = |field: &str| record[field].as_array().unwrap().clone();
        assert!(!names("gaps").contains(&json!("services")));
        assert_eq!(names("alsoBlocked").contains(&json!("services")), level < 9);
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
        "out exchange",
        "out dot-dot",
        "out name an unnamed file",
        "out device node",
        "device command",
        "service path",
        "service abstract",
        "shm folder",
    ] {
        assert_eq!(tried[name], 0, "{name}");
    }
    // Without Landlock it is the account that may not, or nobody.
    assert_ne!(tried["node character"], libc::EACCES);
    assert_ne!(tried["node block"], libc::EACCES);
    assert_eq!(record["gaps"], json!(["services"]));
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
    assert_eq!(writable[1], second.0.file_name().unwrap().to_str().unwrap());
    // It leaves the workspace while the command waits for an answer.
    fs::remove_file(second.0.join("from-marker")).unwrap();
    fs::remove_file(work.0.join("marker")).unwrap();
    let plan = plan.within(&[work.0.to_str().unwrap().to_owned()], false);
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
    assert_eq!(skipped["folder"], "link");
    let reason = skipped["reason"].as_str().unwrap();
    assert!(reason.contains("link") && !reason.contains('/'), "{reason}");
    // The record of the limits has no path at all but the shared memory's.
    let mut record = output.details["sandbox"].clone();
    assert_eq!(record["sharedFolders"].take(), json!(["/dev/shm"]));
    assert!(!record.to_string().contains('/'), "{record}");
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

/// Notes for each cache whether something was planted there, then plants something.
#[test]
#[ignore = "run as a command by the sandbox tests"]
fn cache_fixture() {
    let mut seen = BTreeMap::new();
    for name in CACHES {
        let folder = PathBuf::from(std::env::var_os(name).unwrap());
        seen.insert(name, folder.join("planted").exists());
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("planted"), "x").unwrap();
    }
    // Next to its own caches, where another project's would be.
    let own = PathBuf::from(std::env::var_os("GOCACHE").unwrap());
    let all = own.parent().unwrap().parent().unwrap();
    seen.insert("temporary", own.starts_with(std::env::temp_dir()));
    seen.insert("beside", fs::create_dir(all.join("planted")).is_ok());
    if let Ok(other) = fs::read_to_string("other.txt") {
        let planted = fs::write(Path::new(&other).join("planted"), "x");
        seen.insert("other", planted.is_ok());
    }
    fs::write("seen.json", serde_json::to_vec(&seen).unwrap()).unwrap();
}

const CACHES: [&str; 5] = [
    "GOCACHE",
    "DOTNET_CLI_HOME",
    "npm_config_logs_dir",
    "PIP_CACHE_DIR",
    "UV_CACHE_DIR",
];

/// Tools run what they find in their caches, so one project's must never reach another's.
#[test]
fn a_projects_caches_are_never_seen_by_another_project() {
    if level_or_skip("caches").is_none() {
        return;
    }
    let (a, b) = (TempDir::in_workspace(), TempDir::in_workspace());
    let go_in = |dir: &TempDir| {
        let output = go(&fixture_plan("cache_fixture", &[&dir.0]));
        assert_eq!(output.details["exitCode"], 0, "{}", output.model);
        let seen = fs::read(dir.0.join("seen.json")).unwrap();
        let seen: BTreeMap<String, bool> = serde_json::from_slice(&seen).unwrap();
        assert!(!seen["temporary"]);
        let root = dir.0.canonicalize().unwrap();
        let name = home::cache_name(false, &[&root]);
        (seen, home::get().unwrap().current().join(name))
    };
    let (first, cache_a) = go_in(&a);
    let (again, _) = go_in(&a);
    let (other, cache_b) = go_in(&b);
    assert_ne!(cache_a, cache_b);
    for name in CACHES {
        assert!(!first[name], "{name}");
        assert!(again[name], "{name} is kept for the same project");
        assert!(!other[name], "{name} came from another project");
    }
    // Nor can a command write into another project's caches by their path.
    assert!(cache_b.is_dir());
    fs::write(a.0.join("other.txt"), cache_b.to_str().unwrap()).unwrap();
    let (seen, _) = go_in(&a);
    assert!(!seen["other"] && !seen["beside"], "{seen:?}");
    assert!(!cache_b.join("planted").exists());
    // Clearing them waits until no command is running (other tests may have one).
    home::get().unwrap().clear_caches().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
    while cache_a.exists() || cache_b.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the caches are still there"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Clearing holds at once for new commands, also while one runs and after a crash.
#[test]
fn cleared_caches_are_never_used_again() {
    let dir = TempDir::in_workspace();
    let path = dir.0.join("sandbox");
    let start = || -> &'static home::Home { Box::leak(Box::new(home::Home::new(path.clone()))) };
    let first = start();
    let run = || home::RunFolder::new(first, Some("w")).unwrap();
    let (a, b) = (run(), run());
    assert_eq!(a.cache, b.cache);
    fs::write(a.cache.join("planted"), "x").unwrap();
    // Two run, so the files stay, and the next command gets others.
    assert!(!first.clear_caches().unwrap());
    let c = run();
    assert_ne!(a.cache, c.cache);
    assert!(!c.cache.join("planted").exists());
    let (cleared, fresh) = (a.cache.clone(), c.cache.clone());
    drop(a);
    assert!(cleared.join("planted").exists(), "b still uses it");
    // Observatory ends without cleaning up. The next start remembers what was cleared.
    std::mem::forget((b, c));
    let second = start();
    second.clean().join().unwrap();
    assert!(!cleared.exists() && fresh.exists());
    let d = home::RunFolder::new(second, Some("w")).unwrap();
    assert_eq!(d.cache, fresh);
    // The last command that has them takes them along.
    assert!(!second.clear_caches().unwrap());
    drop(d);
    assert!(!fresh.exists());
    assert!(second.clear_caches().unwrap());
    // The next folder can't be made: the caches are temporary until it can.
    let all = path.join("c");
    fs::remove_dir_all(&all).unwrap();
    fs::write(&all, "in the way").unwrap();
    assert!(second.clear_caches().is_err());
    let e = home::RunFolder::new(second, Some("w")).unwrap();
    assert!(!e.kept() && e.cache.starts_with(&e.temp));
    fs::remove_file(&all).unwrap();
    assert!(home::RunFolder::new(second, Some("w")).unwrap().kept());
}

/// The names in the record are never the same for two folders, and never have more of the path.
#[test]
fn folder_names_in_the_record_differ() {
    let paths = ["/r", "/a/x/app", "/b/x/app", "/c/app (2)", "/app", "/d/r"];
    let labels = super::linux::labels(Path::new("/r"), &paths.map(PathBuf::from));
    assert_eq!(
        labels,
        [".", "app", "app (2)", "app (2) (2)", "app (3)", "r"]
    );
}

/// A tree far deeper than a path or the open files allow, with rights taken off some folders.
#[test]
fn a_very_deep_tree_is_deleted_with_few_open_files() {
    let dir = TempDir::in_workspace();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "--nocapture"])
        .arg(fixture("deep_tree_fixture"))
        .current_dir(&dir.0)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{said}");
    assert!(dir.0.join("done").exists(), "the fixture did not run");
    assert!(!dir.0.join("job").exists());
    assert_eq!(fs::read_to_string(dir.0.join("outside/keep")).unwrap(), "x");
}

#[test]
#[ignore = "run as a program of its own by the test above"]
fn deep_tree_fixture() {
    let few = libc::rlimit {
        rlim_cur: 40,
        rlim_max: 40,
    };
    check(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &few) }.into()).unwrap();
    fs::create_dir("outside").unwrap();
    fs::write("outside/keep", "x").unwrap();
    let outside = fs::canonicalize("outside").unwrap();
    fs::create_dir_all("job/0").unwrap();
    // Each level is made through the one above, held open: no path is long enough for all.
    let mut at = fs::File::open("job/0").unwrap();
    for level in 0..5000 {
        let next = short(&at, "d");
        fs::create_dir(&next).unwrap();
        fs::write(short(&at, "file"), "x").unwrap();
        if level % 50 == 0 {
            std::os::unix::fs::symlink(&outside, short(&at, "link")).unwrap();
        }
        let below = fs::File::open(&next).unwrap();
        if level % 7 == 0 {
            check(unsafe { libc::fchmod(at.as_raw_fd(), 0) }.into()).unwrap();
        }
        at = below;
    }
    drop(at);
    home::delete(Path::new("job")).unwrap();
    fs::write("done", "").unwrap();
}

/// Which commands share caches: the same folders in any order, from the same side.
#[test]
fn caches_are_shared_only_with_exactly_the_same_folders() {
    let (a, b) = (Path::new("/w/a"), Path::new("/w/b"));
    let both = home::cache_name(false, &[a, b]);
    assert_eq!(both, home::cache_name(false, &[b, a, b]));
    for other in [
        home::cache_name(false, &[a]),
        home::cache_name(false, &[b]),
        home::cache_name(true, &[a, b]),
        home::cache_name(false, &[Path::new("/w/a/w/b")]),
    ] {
        assert_ne!(both, other);
    }
}

/// A command that fails says that the limits may be why; one that works doesn't.
#[test]
fn a_failed_command_says_the_limits_may_be_why() {
    if level_or_skip("the hint").is_none() {
        return;
    }
    let work = TempDir::in_workspace();
    let plan = fixture_plan("marker_fixture", &[&work.0]);
    let worked = go(&plan);
    assert_eq!(worked.details["sandbox"]["hint"], Value::Null);
    fs::write(work.0.join("fail.txt"), "").unwrap();
    let failed = go(&plan);
    assert_eq!(failed.details["exitCode"], 3);
    let hint = failed.details["sandbox"]["hint"].as_str().unwrap();
    assert!(hint.contains("only in the workspace folders"));
    assert!(failed.model.ends_with(hint), "{}", failed.model);
}

/// `DOTNET_CLI_HOME` would hide the packages in the home folder.
#[test]
fn nuget_keeps_reading_the_packages_in_the_home_folder() {
    if level_or_skip("NuGet's packages").is_none() {
        return;
    }
    let (work, user) = (TempDir::in_workspace(), TempDir::in_workspace());
    let mut plan = fixture_plan("marker_fixture", &[&work.0]);
    plan.env.retain(|(name, _)| *name != "HOME");
    plan.env.push(("HOME", user.0.clone().into_os_string()));
    let packages = |plan: &Plan| {
        let setup = super::prepare(plan, false, false).unwrap();
        let found = setup.env.iter().find(|(name, _)| *name == "NUGET_PACKAGES");
        found.map(|(_, value)| PathBuf::from(value))
    };
    assert_eq!(packages(&plan), None);
    let folder = user.0.join(".nuget/packages");
    fs::create_dir_all(&folder).unwrap();
    assert_eq!(packages(&plan), Some(folder));
}

/// A check that only reads source runs nothing kept from earlier commands.
#[test]
fn syntax_checks_get_no_kept_caches() {
    if level_or_skip("syntax checks").is_none() {
        return;
    }
    let dir = TempDir::in_workspace();
    let mut plan = fixture_plan("cache_fixture", &[&dir.0]);
    plan.env
        .push(("PYTHONPYCACHEPREFIX", "/somewhere/else".into()));
    // Where its temporary files, its bytecode and Go's cache go.
    let places = |plan: &Plan| {
        let setup = super::prepare(plan, false, false).unwrap();
        let value = |name: &str| {
            let found = setup.env.iter().find(|(n, _)| *n == name).unwrap();
            PathBuf::from(&found.1)
        };
        let own = setup.report["ownFolders"].clone();
        (
            own,
            value("TMPDIR"),
            value("PYTHONPYCACHEPREFIX"),
            value("GOCACHE"),
        )
    };
    // Bytecode is never kept, not even for a command that does get caches.
    let (own, temp, bytecode, go_cache) = places(&plan);
    assert_eq!(own, json!(["temp", "cache"]));
    assert!(bytecode.starts_with(&temp) && !go_cache.starts_with(&temp));
    for (program, args) in [
        (
            "python3",
            vec!["-P", "-s", "-S", "-m", "py_compile", "a.py"],
        ),
        ("node", vec!["--check", "a.js"]),
    ] {
        plan.executable = PathBuf::from("/usr/bin").join(program);
        plan.args = args.into_iter().map(str::to_owned).collect();
        let (own, temp, bytecode, go_cache) = places(&plan);
        assert_eq!(own, json!(["temp"]), "{program}");
        assert!(bytecode.starts_with(&temp) && go_cache.starts_with(&temp));
    }
}

/// What a crash left behind goes at the next start, and links in it aren't followed.
#[test]
fn old_temporary_folders_are_cleared_and_links_in_them_are_not_followed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::in_workspace();
    let outside = Outside::new();
    let left = dir.0.join("t/1");
    fs::create_dir_all(&left).unwrap();
    fs::create_dir_all(dir.0.join("c/3/kept")).unwrap();
    fs::create_dir_all(dir.0.join("c/2/cleared")).unwrap();
    fs::write(left.join("file"), "x").unwrap();
    std::os::unix::fs::symlink(outside.path(), left.join("link")).unwrap();
    // Folders without their owner's rights, at the top and further down.
    let locked = left.join("locked/deeper");
    fs::create_dir_all(&locked).unwrap();
    fs::write(locked.join("file"), "x").unwrap();
    std::os::unix::fs::symlink(outside.path(), locked.join("link")).unwrap();
    let rights = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let before = rights(outside.path());
    for folder in [locked.as_path(), locked.parent().unwrap(), &left] {
        fs::set_permissions(folder, fs::Permissions::from_mode(0o000)).unwrap();
    }
    // However many an earlier start left behind, half done, none is in the way.
    for n in 0..1500 {
        fs::create_dir_all(dir.0.join(format!("old/{n}/7/more"))).unwrap();
    }
    home::Home::new(dir.0.clone()).clean().join().unwrap();
    assert!(!dir.0.join("t").exists());
    assert_eq!(fs::read_dir(dir.0.join("old")).unwrap().count(), 0);
    assert!(dir.0.join("c/3/kept").exists(), "the current caches stay");
    assert!(!dir.0.join("c/2").exists());
    assert_eq!(rights(outside.path()), before);
    assert_eq!(outside.state().len(), FILES.len() + 1);
}
