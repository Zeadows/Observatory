use super::{Plan, checked_folder};
use crate::{chat::service::js_len, dev::tools::js_slice};
use observatory_ollama::CancelToken;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub struct Output {
    pub details: Value,
    pub model: String,
    pub status: &'static str,
    pub launched: bool,
}

#[derive(Default)]
struct Tail {
    bytes: VecDeque<u8>,
    total: usize,
}

impl Tail {
    fn add(&mut self, data: &[u8], cap: usize) {
        self.total = self.total.saturating_add(data.len());
        let data = &data[data.len().saturating_sub(cap)..];
        self.bytes
            .drain(..(self.bytes.len() + data.len()).saturating_sub(cap));
        self.bytes.extend(data);
    }

    fn text(&mut self, cap: usize) -> String {
        let skip = self.bytes.len().saturating_sub(cap);
        let text: String = String::from_utf8_lossy(&self.bytes.make_contiguous()[skip..])
            .chars()
            .map(|c| {
                if c.is_control() && !matches!(c, '\r' | '\n' | '\t') {
                    '�'
                } else {
                    c
                }
            })
            .collect();
        // Replacement characters can expand the selected raw bytes. Keep the newest text.
        let start = text.ceil_char_boundary(text.len().saturating_sub(cap));
        text[start..].to_owned()
    }
}

fn failure_start(line: &str) -> bool {
    let line = line.trim_start().to_ascii_lowercase();
    (line.starts_with("thread '") && line.contains("panicked"))
        || [
            "error",
            "failed ",
            "not ok ",
            "assertionerror",
            "panic",
            "traceback",
        ]
        .iter()
        .any(|prefix| line.starts_with(prefix))
}

fn failure_blocks(earlier: &str, cap: usize) -> String {
    const BLOCKS: usize = 4;
    const CONTEXT_LINES: usize = 4;
    let mut lines = earlier.lines().peekable();
    let mut excerpts = Vec::new();
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        if !failure_start(trimmed)
            && !["E ", "assertion", "left:", "right:"]
                .iter()
                .any(|prefix| trimmed.starts_with(prefix))
        {
            continue;
        }
        let mut block = line.to_owned();
        for _ in 0..CONTEXT_LINES {
            match lines.peek() {
                Some(next) if !failure_start(next) => {
                    block.push('\n');
                    block.push_str(lines.next().unwrap_or_default());
                }
                _ => break,
            }
        }
        // Reserve space for the other blocks and the newline between them.
        excerpts.push(js_slice(
            block.trim_end(),
            cap.saturating_sub(BLOCKS - 1) / BLOCKS,
        ));
        if excerpts.len() == BLOCKS {
            break;
        }
    }
    excerpts.join("\n")
}

fn model_output(
    code: Option<i32>,
    status: &str,
    error: Option<&str>,
    stdout: &str,
    stderr: &str,
    cut: bool,
) -> String {
    let mut out = format!(
        "Exit code: {} ({status})",
        code.map_or_else(|| "none".to_owned(), |n| n.to_string())
    );
    if let Some(error) = error {
        out.push_str(&format!("\n{}", js_slice(error, 300)));
    }
    let stderr = stderr.trim_end();
    let stdout = stdout.trim_end();
    // Give a lone stream the whole budget. Tests often write their diagnostics to stdout.
    const STREAM_BUDGET: usize = 1200;
    let stderr_cap = (2 * STREAM_BUDGET) - js_len(stdout).min(STREAM_BUDGET);
    let stdout_cap = (2 * STREAM_BUDGET) - js_len(stderr).min(STREAM_BUDGET);
    let mut omitted = cut;
    for (name, data, cap) in [
        ("stderr", stderr, stderr_cap),
        ("stdout", stdout, stdout_cap),
    ] {
        if data.is_empty() {
            continue;
        }
        let len = js_len(data);
        if len <= cap {
            out.push_str(&format!("\n{name}:\n{data}"));
            continue;
        }
        omitted = true;
        let mut tail_units = 0;
        let tail_start = data
            .char_indices()
            .rev()
            .find_map(|(i, c)| {
                tail_units += c.len_utf16();
                (tail_units > cap * 2 / 3).then_some(i + c.len_utf8())
            })
            .unwrap_or(0);
        let (earlier, tail) = data.split_at(tail_start);
        // Keep the tail, plus earlier diagnostic lines when the summary alone lacks detail.
        out.push_str(&format!("\n{name} (last):\n{tail}"));
        let diagnostics = failure_blocks(earlier, cap / 3);
        if !diagnostics.is_empty() {
            out.push_str(&format!("\n{name} (earlier diagnostics):\n{diagnostics}"));
        }
    }
    if omitted {
        out.push_str("\nOutput was shortened. The reply shows the captured output.");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_keeps_diagnostics_and_tail_within_a_separate_model_budget() {
        let stderr = format!(
            "error[E0308]: mismatched types\n{}",
            "build output\n".repeat(300)
        );
        let stdout = format!(
            "{}E       AssertionError: expected '11 digits must start with 1'\n1 failed, 20 passed\n",
            "pytest output\n".repeat(300)
        );
        let summary = model_output(Some(1), "exited", None, &stdout, &stderr, false);
        assert!(summary.starts_with("Exit code: 1"));
        assert!(summary.contains("error[E0308]: mismatched types"));
        assert!(summary.contains("expected '11 digits must start with 1'"));
        assert!(summary.contains("1 failed, 20 passed"));
        assert!(summary.contains("Output was shortened"));
        assert!(js_len(&summary) < 2600);
    }

    #[test]
    fn summary_keeps_multiple_cargo_panic_blocks() {
        let failures = "failures:\n\n\
            ---- tests::first stdout ----\n\n\
            thread 'tests::first' (42) panicked at src/lib.rs:51:5:\n\
            assertion `left == right` failed\n  left: 3\n right: 8\n\n\
            ---- tests::second stdout ----\n\n\
            thread 'tests::second' (43) panicked at src/lib.rs:63:5:\n\
            assertion `left == right` failed\n  left: 2\n right: 9\n";
        let stdout = format!(
            "{failures}{}\ntest result: FAILED. 0 passed; 2 failed\n",
            "test output\n".repeat(350)
        );
        let summary = model_output(Some(101), "exited", None, &stdout, "", false);
        for expected in [
            "tests::first",
            "left: 3",
            "right: 8",
            "tests::second",
            "left: 2",
            "right: 9",
            "2 failed",
        ] {
            assert!(summary.contains(expected), "{expected}: {summary}");
        }
        assert!(!failure_start("failures:"));
        assert!(js_len(&summary) < 2600);
    }

    #[test]
    fn summary_keeps_multiple_pytest_failure_blocks_and_summary() {
        let noise = "captured output\n".repeat(150);
        let stdout = format!(
            "________ test_total ________\n>       assert total == 3\n\
             E       assert 2 == 3\nE        + where 2 = total\n\
             tests/test_total.py:19: AssertionError\n{noise}\
             ________ test_discount ________\n>       assert discount == 12\n\
             E       assert 10 == 12\nE        + where 10 = discount\n\
             tests/test_total.py:29: AssertionError\n{noise}\
             FAILED tests/test_total.py::test_total - assert 2 == 3\n\
             FAILED tests/test_total.py::test_discount - assert 10 == 12\n2 failed in 0.08s\n"
        );
        let summary = model_output(Some(1), "exited", None, &stdout, "", false);
        for expected in [
            "E        + where 2 = total",
            "E        + where 10 = discount",
            "FAILED tests/test_total.py::test_total",
            "FAILED tests/test_total.py::test_discount",
            "2 failed in 0.08s",
        ] {
            assert!(summary.contains(expected), "{expected}: {summary}");
        }
        assert!(js_len(&summary) < 2600);
    }

    #[test]
    fn summary_keeps_multiple_node_failure_blocks() {
        let noise = "  # console output\n".repeat(250);
        let stdout = format!(
            "TAP version 13\n# Subtest: first\nnot ok 1 - first\n  ---\n  duration_ms: 7\n\
             AssertionError [ERR_ASSERTION]: first value differs\n  expected: 7\n  actual: 2\n{noise}\
             # Subtest: second\nnot ok 2 - second\n  ---\n  duration_ms: 9\n\
             AssertionError [ERR_ASSERTION]: second value differs\n  expected: 3\n  actual: 1\n{noise}\
             # tests 2\n# pass 0\n# fail 2\n"
        );
        let summary = model_output(Some(1), "exited", None, &stdout, "", false);
        for expected in [
            "not ok 1 - first",
            "first value differs",
            "expected: 7",
            "not ok 2 - second",
            "second value differs",
            "expected: 3",
            "# fail 2",
        ] {
            assert!(summary.contains(expected), "{expected}: {summary}");
        }
        assert!(js_len(&summary) < 2600);
    }

    #[test]
    fn raw_byte_limit_and_lossy_conversion_keep_the_end() {
        let mut tail = Tail::default();
        tail.add(b"before\xff\xfeend", 32);
        assert_eq!(tail.text(5), "end");
        assert_eq!(tail.text(6), "\u{fffd}end");
    }
}

/// F5: checked immediately before the program is created, while the launch lock that changes
/// from another computer also take is held. An error stops the launch with that reason.
pub type LaunchCheck<'a> = dyn Fn() -> Result<(), String> + 'a;

pub fn run(plan: &Plan, limits: &Value, cancel: &CancelToken) -> Output {
    run_inner(plan, limits, cancel, false, None)
}

/// [`run`] with a check at the moment of launch (see [`LaunchCheck`]).
pub fn run_checked(
    plan: &Plan,
    limits: &Value,
    cancel: &CancelToken,
    check: &LaunchCheck<'_>,
) -> Output {
    run_inner(plan, limits, cancel, false, Some(check))
}

pub fn run_readonly_git(plan: &Plan, limits: &Value, cancel: &CancelToken) -> Output {
    run_inner(plan, limits, cancel, true, None)
}

fn run_inner(
    plan: &Plan,
    limits: &Value,
    cancel: &CancelToken,
    readonly_git: bool,
    check: Option<&LaunchCheck<'_>>,
) -> Output {
    let start = Instant::now();
    let cap = limits["outputBytes"].as_u64().unwrap_or(8192) as usize;
    let seconds = limits["seconds"].as_u64().unwrap_or(120);
    let deadline = start + Duration::from_secs(seconds);
    let mut code = None;
    let mut stdout = Tail::default();
    let mut stderr = Tail::default();
    let mut error = None;
    let mut launched = false;
    let status = match launch(plan, cancel, readonly_git, check) {
        Err(e) => {
            error = Some(e);
            if cancel.is_cancelled() {
                "stopped"
            } else {
                "failed"
            }
        }
        Ok((mut child, tree)) => {
            launched = true;
            let mut out = child.stdout.take().expect("piped stdout");
            let mut err = child.stderr.take().expect("piped stderr");
            let mut status = loop {
                let pumped = platform::pump(&mut out, &mut stdout, cap)
                    .and_then(|()| platform::pump(&mut err, &mut stderr, cap));
                if let Err(e) = pumped {
                    error = Some(format!("Could not capture output: {e}"));
                    break "failed";
                }
                if cancel.is_cancelled() {
                    break "stopped";
                }
                if Instant::now() >= deadline {
                    error = Some(format!(
                        "The command reached its {seconds}-second time limit."
                    ));
                    break "timed out";
                }
                match platform::exited(&mut child) {
                    Ok(true) => break "exited",
                    Ok(false) => std::thread::sleep(Duration::from_millis(20)),
                    Err(e) => {
                        error = Some(format!("Could not wait for command: {e}"));
                        break "failed";
                    }
                }
            };
            // Also kill any descendants when the immediate child exits normally.
            drop(tree);
            match child.wait() {
                Ok(exit) if status == "exited" => {
                    code = exit.code();
                    #[cfg(target_os = "linux")]
                    {
                        use std::os::unix::process::ExitStatusExt;
                        if let Some(signal) = exit.signal() {
                            error = Some(format!("Command killed by signal {signal}."));
                            status = "killed";
                        }
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    error = Some(format!("Could not reap command: {e}"));
                    status = "failed";
                }
            }
            // Once the tree is gone, drain what is already buffered without waiting for EOF.
            let pumped = platform::pump(&mut out, &mut stdout, cap)
                .and_then(|()| platform::pump(&mut err, &mut stderr, cap));
            if let Err(e) = pumped {
                error = Some(format!("Could not finish capturing output: {e}"));
                if status == "exited" {
                    status = "failed";
                }
            }
            status
        }
    };
    let stderr_cap = stderr.total.min(cap - stdout.total.min(cap / 2));
    let stdout_cap = cap - stderr_cap;
    let truncated = stdout.total > stdout_cap || stderr.total > stderr_cap;
    let stdout = stdout.text(stdout_cap);
    let stderr = stderr.text(stderr_cap);
    let model = model_output(code, status, error.as_deref(), &stdout, &stderr, truncated);
    let mut details = plan.details();
    details["status"] = json!(status);
    details["launched"] = json!(launched);
    details["exitCode"] = json!(code);
    details["durationMs"] = json!(start.elapsed().as_millis() as u64);
    details["stdout"] = json!(stdout);
    details["stderr"] = json!(stderr);
    details["truncated"] = json!(truncated);
    details["error"] = json!(error);
    Output {
        details,
        model,
        status,
        launched,
    }
}

fn launch(
    plan: &Plan,
    cancel: &CancelToken,
    readonly_git: bool,
    check: Option<&LaunchCheck<'_>>,
) -> Result<(Child, platform::Tree), String> {
    let folder = checked_folder(&plan.place)?;
    super::safety::validate(plan).map_err(str::to_owned)?;
    if plan.executable.canonicalize().ok().as_ref() != Some(&plan.target) {
        return Err("The executable path changed before launch.".into());
    }
    let mut cmd = Command::new(&plan.executable);
    cmd.env_clear()
        .envs(plan.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if readonly_git {
        use super::git_read;
        let args = git_read::arguments(plan)
            .ok_or("Read-only Git requires a checked repository with plain, single-link files.")?;
        cmd.args(args)
            .envs(git_read::ENV.iter().copied())
            .env("GIT_CONFIG_GLOBAL", git_read::NULL_FILE);
    } else {
        cmd.args(&plan.args);
    }
    if cancel.is_cancelled() {
        return Err("Stopped before launch.".into());
    }
    #[cfg(test)]
    crate::test_support::pauses::hit("launch", &plan.place.root);
    // F5: the approval is checked again under the launch lock, held until the program exists.
    let _held = match check {
        Some(check) => {
            let held = crate::permissions::mode::launch_lock();
            check()?;
            Some(held)
        }
        None => None,
    };
    platform::spawn(cmd, &folder, plan).map_err(|e| format!("Could not start program: {e}"))
}

fn read_available(
    reader: &mut impl Read,
    tail: &mut Tail,
    cap: usize,
    available: usize,
) -> io::Result<bool> {
    let mut buf = [0; 8192];
    let len = buf.len().min(available);
    match reader.read(&mut buf[..len]) {
        Ok(0) => Ok(false),
        Ok(n) => {
            tail.add(&buf[..n], cap);
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::Foundation::{ERROR_BROKEN_PIPE, HANDLE};
    use windows_sys::Win32::System::{JobObjects::*, Pipes::PeekNamedPipe, Threading::*};

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtResumeProcess(process: HANDLE) -> i32;
    }

    pub struct Tree {
        _kill_on_close: OwnedHandle,
    }

    pub fn spawn(
        mut cmd: Command,
        folder: &crate::win_fs::Opened,
        _plan: &Plan,
    ) -> io::Result<(Child, Tree)> {
        // No child code executes until the job is assigned. Command owns the child and its
        // stdio handles; the job is private and its last handle kills the whole tree.
        unsafe {
            let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if raw.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = Tree {
                _kill_on_close: OwnedHandle::from_raw_handle(raw),
            };
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                raw,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                std::mem::size_of_val(&info) as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let mut child = cmd
                .current_dir(&folder.final_path)
                .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
                .spawn()?;
            let process = child.as_raw_handle();
            let result = if AssignProcessToJobObject(raw, process) == 0 {
                Err(io::Error::last_os_error())
            } else if NtResumeProcess(process) < 0 {
                Err(io::Error::other(
                    "Windows could not resume the job's process.",
                ))
            } else {
                Ok(())
            };
            if let Err(e) = result {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
            Ok((child, job))
        }
    }

    pub fn exited(child: &mut Child) -> io::Result<bool> {
        child.try_wait().map(|s| s.is_some())
    }

    pub fn pump(
        pipe: &mut (impl Read + AsRawHandle),
        tail: &mut Tail,
        cap: usize,
    ) -> io::Result<()> {
        for _ in 0..32 {
            let mut available = 0;
            // The runner is the sole reader, so a successful peek makes the read nonblocking.
            if unsafe {
                PeekNamedPipe(
                    pipe.as_raw_handle(),
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut available,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                let e = io::Error::last_os_error();
                if e.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
                    break;
                }
                return Err(e);
            }
            if available == 0 || !read_available(pipe, tail, cap, available as usize)? {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;

    pub struct Tree(libc::pid_t);

    impl Drop for Tree {
        fn drop(&mut self) {
            // The child has not been reaped, so the group id cannot have been reused.
            unsafe {
                libc::kill(-self.0, libc::SIGKILL);
            }
        }
    }

    pub fn spawn(
        mut cmd: Command,
        folder: &crate::win_fs::Opened,
        plan: &Plan,
    ) -> io::Result<(Child, Tree)> {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        // execvp may fall back to a shell on ENOEXEC. Invoke execve directly.
        let path = CString::new(plan.executable.as_os_str().as_bytes())?;
        let argv: Vec<CString> = std::iter::once(Ok(path.clone()))
            .chain(plan.args.iter().map(|a| CString::new(a.as_bytes())))
            .collect::<Result<_, _>>()?;
        let env: Vec<CString> = plan
            .env
            .iter()
            .map(|(key, val)| {
                let mut entry = format!("{key}=").into_bytes();
                entry.extend_from_slice(val.as_os_str().as_bytes());
                CString::new(entry)
            })
            .collect::<Result<_, _>>()?;
        // These C strings own stable buffers. Prepare null-terminated pointer vectors before fork.
        let pointers = |items: &[CString]| -> Vec<usize> {
            items
                .iter()
                .map(|s| s.as_ptr() as usize)
                .chain([0])
                .collect()
        };
        let args = pointers(&argv);
        let vars = pointers(&env);
        let fd = folder.file.as_raw_fd();
        unsafe {
            cmd.process_group(0).pre_exec(move || {
                if libc::fchdir(fd) != 0 {
                    return Err(io::Error::last_os_error());
                }
                // Where permitted, a fresh network namespace has no host interfaces/routes.
                // Unprivileged desktop systems often refuse this. The ask card states the limit.
                libc::unshare(libc::CLONE_NEWNET);
                restrict_network();
                let _keep_alive = (&argv, &env);
                libc::execve(path.as_ptr(), args.as_ptr().cast(), vars.as_ptr().cast());
                Err(io::Error::last_os_error())
            });
        }
        let mut child = cmd.spawn()?;
        let tree = Tree(child.id() as libc::pid_t);
        for fd in [
            child.stdout.as_ref().unwrap().as_raw_fd(),
            child.stderr.as_ref().unwrap().as_raw_fd(),
        ] {
            if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } == -1 {
                let err = io::Error::last_os_error();
                drop(tree);
                let _ = child.wait();
                return Err(err);
            }
        }
        Ok((child, tree))
    }

    // Keep local Unix sockets for toolchains, while denying direct network sockets.
    // Reject alternate syscall ABIs and io_uring, which can create sockets too.
    #[cfg(all(
        target_endian = "little",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    fn restrict_network() {
        #[cfg(target_arch = "x86_64")]
        const ARCH: u32 = 0xc000_003e;
        #[cfg(target_arch = "aarch64")]
        const ARCH: u32 = 0xc000_00b7;
        const LOAD_WORD: u16 = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
        const EQ: u16 = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
        const GE: u16 = (libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K) as u16;
        const RETURN: u16 = (libc::BPF_RET | libc::BPF_K) as u16;
        const DENY: u32 = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
        let ins = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
        let mut filter = [
            ins(LOAD_WORD, 0, 0, 4), // seccomp_data.arch
            ins(EQ, 1, 0, ARCH),
            ins(RETURN, 0, 0, DENY),
            ins(LOAD_WORD, 0, 0, 0),    // seccomp_data.nr
            ins(GE, 0, 1, 0x4000_0000), // x32 ABI
            ins(RETURN, 0, 0, DENY),
            ins(EQ, 0, 1, libc::SYS_io_uring_setup as u32),
            ins(RETURN, 0, 0, DENY),
            ins(EQ, 0, 3, libc::SYS_socket as u32),
            ins(LOAD_WORD, 0, 0, 16), // low word of seccomp_data.args[0]
            ins(EQ, 1, 0, libc::AF_UNIX as u32),
            ins(RETURN, 0, 0, DENY),
            ins(RETURN, 0, 0, libc::SECCOMP_RET_ALLOW),
        ];
        let program = libc::sock_fprog {
            len: filter.len() as u16,
            filter: filter.as_mut_ptr(),
        };
        // Both operations are non-allocating and valid in pre_exec. Older kernels and
        // externally constrained environments can refuse them; the UI states that limit.
        unsafe {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 {
                libc::prctl(
                    libc::PR_SET_SECCOMP,
                    libc::SECCOMP_MODE_FILTER,
                    &raw const program,
                );
            }
        }
    }

    #[cfg(not(all(
        target_endian = "little",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )))]
    fn restrict_network() {}

    pub fn exited(child: &mut Child) -> io::Result<bool> {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                child.id(),
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result == 0 {
            return Ok(unsafe { info.si_pid() } != 0);
        }
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::Interrupted {
            Ok(false)
        } else {
            Err(error)
        }
    }

    pub fn pump(pipe: &mut impl Read, tail: &mut Tail, cap: usize) -> io::Result<()> {
        for _ in 0..32 {
            if !read_available(pipe, tail, cap, 8192)? {
                break;
            }
        }
        Ok(())
    }
}
