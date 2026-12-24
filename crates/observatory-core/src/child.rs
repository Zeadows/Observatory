//! Child processes that cannot outlive Observatory.
//!
//! A plain `std::process::Child` keeps running if Observatory crashes or is killed; a
//! measured example is `nvidia-smi` in loop mode, which runs on forever as an orphan.
//! [`spawn_supervised`] prevents that on Windows by putting every child in one process-wide
//! job object created with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. The job handle is never
//! closed by us; Windows closes it when Observatory's process ends for any reason, and that
//! kills every process still in the job (including the child's own children).
//!
//! It also sets `CREATE_NO_WINDOW`, so console tools never flash a window from the GUI app.
//!
//! Known gap: a child is assigned to the job just after it starts, so a crash inside that
//! window of a few microseconds could still leave it running.
//!
//! Linux (S9): every child is started in a process group of its own with `PR_SET_PDEATHSIG` set
//! to SIGKILL (in `pre_exec`, before the program runs), so the kernel kills it when Observatory
//! ends for any reason, a crash included. The signal is tied to the *thread* that started the
//! child, not the process, so every child is started from one long-lived spawner thread that
//! never ends while Observatory runs. If Observatory is already gone when the child checks, the
//! child refuses to run. [`OwnedTree::terminate`] sends SIGTERM to the whole group, waits, then
//! SIGKILL. Known gaps: the kernel's signal reaches only the child itself, so grandchildren (an
//! Ollama runner) end with it only if they notice it is gone; a normal Off or exit ends the
//! whole group. A tree can't be released to outlive Observatory (see [`OwnedTree::release`]).
//!
//! Other platforms: children are spawned normally. Callers still kill them on drop.
//!
//! S8a: [`spawn_tree`] is for a long-lived service that starts children of its own (Ollama's
//! `ollama serve` starts a runner process per loaded model). The service gets a job object of
//! its own, also kill-on-close, so [`OwnedTree::terminate`] ends the whole tree at once (not
//! only the first process), and [`OwnedTree::release`] can let it outlive Observatory when the
//! owner asks for that. It is deliberately not in the process-wide job, which would kill it
//! at exit whatever the owner chose.

use std::io;
use std::process::{Child, Command};
use std::time::Duration;

/// Spawns `command` so that it is killed when Observatory exits, and without a console
/// window. Fails closed: if the child cannot be supervised it is killed and an error returned.
pub fn spawn_supervised(command: &mut Command) -> io::Result<Child> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
        let mut child = command.spawn()?;
        if let Err(err) = windows::process_job().and_then(|job| job.assign(&child)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }
        Ok(child)
    }
    #[cfg(target_os = "linux")]
    {
        linux::spawn_guarded(command)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        command.spawn()
    }
}

/// A service process in a kill-on-close job object of its own (see the module docs). Ending
/// the job ends the process and every process it started.
#[derive(Debug)]
pub struct OwnedTree {
    child: Child,
    #[cfg(windows)]
    job: Option<windows::Job>,
    /// Linux: the tree's process group still has to be ended when this is dropped (cleared by
    /// [`OwnedTree::terminate`], which ends it itself).
    #[cfg(target_os = "linux")]
    armed: bool,
}

/// Linux: dropping a tree that was neither terminated nor released ends its whole process group
/// (on Windows, dropping the job does the same).
#[cfg(target_os = "linux")]
impl Drop for OwnedTree {
    fn drop(&mut self) {
        if self.armed {
            linux::end_group(&mut self.child, Duration::ZERO);
        }
    }
}

/// Starts `command` as an [`OwnedTree`], without a console window. Fails closed: if the job
/// cannot be set up the process is killed and an error returned.
pub fn spawn_tree(command: &mut Command) -> io::Result<OwnedTree> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
        let mut child = command.spawn()?;
        match windows::Job::new().and_then(|job| job.assign(&child).map(|()| job)) {
            Ok(job) => Ok(OwnedTree {
                child,
                job: Some(job),
            }),
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(err)
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        Ok(OwnedTree {
            child: linux::spawn_guarded(command)?,
            armed: true,
        })
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Ok(OwnedTree {
            child: command.spawn()?,
        })
    }
}

/// [`spawn_tree`] for a program that must not run a single instruction outside its job (a
/// plug-in, D20): on Windows the process is created suspended, put in its own kill-on-close job
/// and only then resumed, so even a child it starts at once is in the job. Linux needs nothing
/// more than [`spawn_tree`]: its guards are set before the program runs.
pub fn spawn_tree_suspended(command: &mut Command) -> io::Result<OwnedTree> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_SUSPENDED: u32 = 0x0000_0004;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // The job first: if it can't be made, nothing is started at all.
        let job = windows::Job::new()?;
        command.creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW);
        let mut child = command.spawn()?;
        let assigned = job.assign(&child);
        #[cfg(test)]
        tests::before_resume(&child, job.handle());
        match assigned.and_then(|()| windows::resume(&child)) {
            Ok(()) => Ok(OwnedTree {
                child,
                job: Some(job),
            }),
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(err)
            }
        }
    }
    #[cfg(not(windows))]
    {
        spawn_tree(command)
    }
}

impl OwnedTree {
    /// The first process's id.
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// The first process, for its piped output.
    pub fn child_mut(&mut self) -> &mut Child {
        &mut self.child
    }

    /// `Some(code)` once the first process has ended (`None` inside when it had no code).
    pub fn exited(&mut self) -> Option<Option<i32>> {
        // Linux: asked without reaping it, so its process id (which is also its group's id)
        // can't be reused by another program before the group is ended.
        #[cfg(target_os = "linux")]
        {
            linux::exited_no_reap(&self.child)
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.child.try_wait().ok().flatten().map(|s| s.code())
        }
    }

    /// Ends the whole tree and waits (bounded) for the first process to be gone. On Linux the
    /// group gets SIGTERM first and SIGKILL after half of `wait` (at once when the first process
    /// already ended), so Ollama can close cleanly.
    pub fn terminate(&mut self, wait: Duration) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.armed = false;
            linux::end_group(&mut self.child, wait)
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.terminate_other(wait)
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn terminate_other(&mut self, wait: Duration) -> bool {
        #[cfg(windows)]
        if let Some(job) = &self.job {
            job.terminate();
        }
        let _ = self.child.kill();
        let until = std::time::Instant::now() + wait;
        loop {
            if self.child.try_wait().ok().flatten().is_some() {
                return true;
            }
            if std::time::Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Whether [`OwnedTree::release`] can work on this platform (S9: not on Linux).
    pub const CAN_RELEASE: bool = !cfg!(target_os = "linux");

    /// Lets the tree outlive Observatory: the job stops being kill-on-close and its handle is
    /// closed. Used only when the owner turned "Stop local AI when Observatory closes" off.
    /// Returns the first process's handle (dropping it does not end the process).
    #[cfg(not(target_os = "linux"))]
    pub fn release(mut self) -> io::Result<Child> {
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            job.set_kill_on_close(false)?;
        }
        Ok(self.child)
    }

    /// Linux: a tree can't outlive Observatory, because the kernel's parent-death signal can't
    /// be taken back once the child runs. Answers `Unsupported`; dropping `self` here ends the
    /// tree, so a tree Observatory started always stops with Observatory.
    #[cfg(target_os = "linux")]
    pub fn release(self) -> io::Result<Child> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            linux::CANNOT_RELEASE,
        ))
    }

    /// How many processes the tree has now (Windows: in its job; Linux: running in its process
    /// group; `None` elsewhere or on failure).
    pub fn active_processes(&self) -> Option<u32> {
        #[cfg(windows)]
        {
            self.job.as_ref().and_then(windows::Job::active_processes)
        }
        #[cfg(target_os = "linux")]
        {
            linux::group_members(self.child.id())
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            None
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) mod linux {
    use std::io;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Mutex, OnceLock, PoisonError};
    use std::time::{Duration, Instant};

    pub const CANNOT_RELEASE: &str =
        "on Linux a program Observatory started always stops when Observatory closes";

    type Job = Box<dyn FnOnce() + Send>;

    /// The one thread every child is started from. `PR_SET_PDEATHSIG` fires when the thread
    /// that forked the child ends, so a short-lived thread (a command handler, a worker that is
    /// paused) would kill its children early. This thread waits for work for as long as
    /// Observatory runs.
    fn spawner() -> io::Result<&'static Mutex<Sender<Job>>> {
        static SPAWNER: OnceLock<Result<Mutex<Sender<Job>>, String>> = OnceLock::new();
        SPAWNER
            .get_or_init(|| {
                let (tx, rx) = channel::<Job>();
                std::thread::Builder::new()
                    .name("observatory-spawner".into())
                    .spawn(move || {
                        for job in rx {
                            job();
                        }
                    })
                    .map(|_| Mutex::new(tx))
                    .map_err(|e| e.to_string())
            })
            .as_ref()
            .map_err(|e| io::Error::other(format!("cannot start the spawner thread: {e}")))
    }

    /// Starts `command` in a process group of its own, with SIGKILL as its parent-death signal,
    /// from the spawner thread. The child refuses to run if Observatory has already gone.
    pub fn spawn_guarded(command: &mut Command) -> io::Result<Child> {
        let parent = std::process::id() as libc::pid_t;
        command.process_group(0);
        let (kill, unused): (libc::c_ulong, libc::c_ulong) = (libc::SIGKILL as libc::c_ulong, 0);
        // SAFETY: the closure runs in the forked child before exec and makes only
        // async-signal-safe calls (prctl, getppid); its errors don't allocate.
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, kill, unused, unused, unused) != 0 {
                    return Err(io::Error::last_os_error());
                }
                // Observatory ended between the fork and the prctl: don't run orphaned.
                if libc::getppid() != parent {
                    return Err(io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
        // The command is lent to the spawner thread and given back.
        let owned = std::mem::replace(command, Command::new("/"));
        let (tx, rx) = channel();
        let job: Job = Box::new(move || {
            let mut owned = owned;
            let result = owned.spawn();
            let _ = tx.send((owned, result));
        });
        spawner()?
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(job)
            .map_err(|_| io::Error::other("the spawner thread has ended"))?;
        let (owned, result) = rx
            .recv()
            .map_err(|_| io::Error::other("the spawner thread has ended"))?;
        *command = owned;
        result
    }

    /// Whether `child` has ended, asked without reaping it (`WNOWAIT`): `Some(code)` with the
    /// exit code, or `Some(None)` when a signal ended it.
    pub fn exited_no_reap(child: &Child) -> Option<Option<i32>> {
        // SAFETY: an all-zero siginfo_t is valid; waitid writes into it.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: `info` is valid for writing; WNOHANG makes the call return at once.
        let r = unsafe {
            libc::waitid(
                libc::P_PID,
                child.id() as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if r != 0 {
            // ECHILD: already reaped, so certainly ended.
            return Some(None);
        }
        // SAFETY: waitid filled `info`; si_pid stays 0 while the child is still running.
        let (pid, code, status) = unsafe { (info.si_pid(), info.si_code, info.si_status()) };
        if pid == 0 {
            return None;
        }
        Some((code == libc::CLD_EXITED).then_some(status))
    }

    fn signal_group(leader: &Child, signal: libc::c_int) {
        // SAFETY: a plain system call. The leader has not been reaped (it is asked about with
        // `exited_no_reap` only), so its id is still this group's and can't name anyone else.
        unsafe { libc::killpg(leader.id() as libc::pid_t, signal) };
    }

    /// Ends the group led by `child`: SIGTERM, up to half of `wait` for the leader to end, then
    /// SIGKILL to whatever is left of the group (Ollama's runners may outlive the leader), and
    /// the leader is reaped. Returns whether the leader is gone (within `wait`, or at least
    /// half a second when `wait` is zero).
    pub fn end_group(child: &mut Child, wait: Duration) -> bool {
        let start = Instant::now();
        if exited_no_reap(child).is_none() && !wait.is_zero() {
            signal_group(child, libc::SIGTERM);
            let grace = start + wait / 2;
            while exited_no_reap(child).is_none() && Instant::now() < grace {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        signal_group(child, libc::SIGKILL);
        let until = start + wait.max(Duration::from_millis(500));
        loop {
            if child.try_wait().ok().flatten().is_some() {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// How many processes in the group `pgid` are still running (zombies not counted), read
    /// from `/proc`.
    pub fn group_members(pgid: u32) -> Option<u32> {
        let mut n = 0;
        for entry in std::fs::read_dir("/proc").ok()?.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
                continue; // ended while listing
            };
            if let Some((state, group)) = state_and_group(&stat)
                && group == pgid
                && state != 'Z'
                && state != 'X'
            {
                n += 1;
            }
        }
        Some(n)
    }

    /// The state and process group from a `/proc/<pid>/stat` line. The program name in
    /// brackets may itself hold spaces and brackets, so the fields are read after the last `)`.
    pub fn state_and_group(stat: &str) -> Option<(char, u32)> {
        let rest = &stat[stat.rfind(')')? + 1..];
        let mut fields = rest.split_whitespace();
        let state = fields.next()?.chars().next()?;
        let _ppid = fields.next()?;
        let group = fields.next()?.parse().ok()?;
        Some((state, group))
    }
}

#[cfg(windows)]
pub(crate) mod windows {
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
        QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    };

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtResumeProcess(process: HANDLE) -> i32;
    }

    /// Lets a process created suspended run (every thread of it, which is only the first one).
    pub fn resume(child: &Child) -> io::Result<()> {
        // SAFETY: the handle is the child's own, open for as long as `child` lives.
        if unsafe { NtResumeProcess(child.as_raw_handle()) } < 0 {
            return Err(io::Error::other("Windows could not resume the new process"));
        }
        Ok(())
    }

    /// An owned kill-on-close job object. Dropping it kills every process assigned to it.
    #[derive(Debug)]
    pub struct Job(HANDLE);

    // SAFETY: a job handle is a kernel handle usable from any thread; the Win32 job APIs
    // used here are thread-safe.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        pub fn new() -> io::Result<Self> {
            // SAFETY: null attributes and name create an unnamed job with default security.
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = Job(handle);
            job.set_kill_on_close(true)?;
            Ok(job)
        }

        /// Sets or clears `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
        pub fn set_kill_on_close(&self, on: bool) -> io::Result<()> {
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            if on {
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            }
            // SAFETY: `info` is a valid, correctly sized JOBOBJECT_EXTENDED_LIMIT_INFORMATION.
            let ok = unsafe {
                SetInformationJobObject(
                    self.0,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        /// How many processes are in the job now.
        pub fn active_processes(&self) -> Option<u32> {
            let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            // SAFETY: `info` is a valid, correctly sized out-buffer; the length out-pointer
            // may be null.
            let ok = unsafe {
                QueryInformationJobObject(
                    self.0,
                    JobObjectBasicAccountingInformation,
                    (&raw mut info).cast(),
                    size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    std::ptr::null_mut(),
                )
            };
            (ok != 0).then_some(info.ActiveProcesses)
        }

        /// Ends every process in the job now.
        pub fn terminate(&self) {
            // SAFETY: the handle is valid; exit code 1 for every process.
            unsafe { TerminateJobObject(self.0, 1) };
        }

        #[cfg(test)]
        pub fn handle(&self) -> HANDLE {
            self.0
        }

        pub fn assign(&self, child: &Child) -> io::Result<()> {
            // SAFETY: both handles are valid for the duration of the call.
            let ok = unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle() as HANDLE) };
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: we own the handle and close it exactly once.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// The process-wide job. Kept in a static so it lives until the process ends.
    pub fn process_job() -> io::Result<&'static Job> {
        static JOB: OnceLock<Result<Job, String>> = OnceLock::new();
        JOB.get_or_init(|| Job::new().map_err(|e| e.to_string()))
            .as_ref()
            .map_err(|e| io::Error::other(format!("cannot create process job object: {e}")))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::windows::Job;
    use std::cell::{Cell, RefCell};
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::rc::Rc;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::HANDLE;

    type Look = Box<dyn FnOnce(&Child, HANDLE)>;
    thread_local! {
        static BEFORE_RESUME: RefCell<Option<Look>> = const { RefCell::new(None) };
    }

    /// Called by `spawn_tree_suspended` when the process is made and not yet resumed.
    pub(super) fn before_resume(child: &Child, job: HANDLE) {
        if let Some(look) = BEFORE_RESUME.take() {
            look(child, job);
        }
    }

    fn in_job(child: &Child, job: HANDLE) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::IsProcessInJob;
        let mut inside = 0;
        // SAFETY: both handles are open.
        let ok = unsafe { IsProcessInJob(child.as_raw_handle().cast(), job, &raw mut inside) };
        ok != 0 && inside != 0
    }

    fn long_running() -> Command {
        // A system tool that runs for ~30 s and needs no network: ping to loopback.
        let mut cmd = Command::new("ping");
        cmd.args(["-n", "30", "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000);
        cmd
    }

    #[test]
    fn closing_the_job_kills_its_processes() {
        let job = Job::new().expect("job");
        let mut child = long_running().spawn().expect("spawn ping");
        job.assign(&child).expect("assign");
        assert!(
            child.try_wait().unwrap().is_none(),
            "child should be running"
        );

        drop(job); // what Windows does when Observatory's process ends
        let deadline = Instant::now() + Duration::from_secs(5);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("child outlived its job");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn supervised_children_join_the_process_job() {
        use std::os::windows::io::AsRawHandle;
        let mut child = super::spawn_supervised(&mut long_running()).expect("spawn");
        let job = super::windows::process_job().expect("job");
        let mut in_job = 0;
        // SAFETY: both handles are valid; IsProcessInJob writes one BOOL.
        let ok = unsafe {
            windows_sys::Win32::System::JobObjects::IsProcessInJob(
                child.as_raw_handle() as _,
                job.handle(),
                &mut in_job,
            )
        };
        let _ = child.kill();
        let _ = child.wait();
        assert_ne!(ok, 0, "IsProcessInJob failed");
        assert_ne!(in_job, 0, "supervised child is not in the process job");
    }

    /// `cmd` running `ping`: a parent with a child of its own, like `ollama serve` and the
    /// runner it starts for a model.
    fn parent_with_child() -> Command {
        let mut cmd = Command::new("cmd");
        cmd.args(["/D", "/C", "ping -n 30 127.0.0.1 >NUL"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Whether a process with this id is running (Windows' own `tasklist`, no window).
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

    #[test]
    fn terminating_a_tree_ends_its_children_too() {
        let mut tree = super::spawn_tree(&mut parent_with_child()).expect("spawn");
        // At least cmd and ping: on the GitHub runner a console host can join the job too.
        let mut seen = None;
        let deadline = Instant::now() + Duration::from_secs(15);
        while !seen.is_some_and(|n| n >= 2) {
            assert!(
                Instant::now() < deadline,
                "timed out: cmd starts ping (processes in the job: {seen:?})"
            );
            std::thread::sleep(Duration::from_millis(20));
            seen = tree.active_processes();
        }
        assert!(
            tree.terminate(Duration::from_secs(5)),
            "the first process ended"
        );
        wait_until("every process in the tree ends", || {
            tree.active_processes() == Some(0)
        });
    }

    #[test]
    fn a_tree_dropped_without_stopping_is_still_killed() {
        // What happens when Observatory crashes: its handles close and the job ends the tree.
        let tree = super::spawn_tree(&mut long_running()).expect("spawn");
        let pid = tree.id();
        assert!(running(pid));
        drop(tree);
        wait_until("the dropped tree's process ends", || !running(pid));
    }

    /// D20: a plug-in runs only once it is in its job, and gets its own output and exit code.
    #[test]
    fn a_tree_started_suspended_runs_and_its_child_is_in_the_job() {
        let mut cmd = Command::new("cmd");
        // The first process ends at once; the one it started stays.
        let marker = std::env::temp_dir().join(format!("observatory-ran-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        cmd.args([
            "/D",
            "/C",
            "echo ran>%RAN% & start /B ping -n 30 127.0.0.1 >NUL & exit 3",
        ])
        .env("RAN", &marker)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        // Between the start and the resume it is in a job already and has done nothing, however
        // long that takes.
        let looked = Rc::new(Cell::new(false));
        BEFORE_RESUME.set(Some(Box::new({
            let (looked, marker) = (Rc::clone(&looked), marker.clone());
            move |child, job| {
                std::thread::sleep(Duration::from_millis(700));
                // Its own job: under cargo every process is in some job.
                assert!(in_job(child, job), "it is in its job before it runs");
                assert!(!marker.exists(), "it ran before it was resumed");
                looked.set(true);
            }
        })));
        let mut tree = super::spawn_tree_suspended(&mut cmd).expect("spawn");
        assert!(looked.get(), "it is started suspended");
        let status = tree.child_mut().wait().expect("it was resumed and ended");
        assert!(marker.exists());
        let _ = std::fs::remove_file(&marker);
        assert_eq!(status.code(), Some(3));
        assert!(tree.active_processes().is_some_and(|n| n >= 1));
        drop(tree);
        let missing = super::spawn_tree_suspended(&mut Command::new("no-such-program-here.exe"));
        assert!(missing.is_err());
    }

    #[test]
    fn a_released_tree_outlives_its_job() {
        let tree = super::spawn_tree(&mut long_running()).expect("spawn");
        let mut child = tree.release().expect("release");
        std::thread::sleep(Duration::from_millis(300));
        let still_running = child.try_wait().unwrap().is_none();
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            still_running,
            "a released tree keeps running after its job handle closed"
        );
    }

    #[test]
    fn a_tree_is_not_in_the_process_wide_job() {
        use std::os::windows::io::AsRawHandle;
        let mut tree = super::spawn_tree(&mut long_running()).expect("spawn");
        let job = super::windows::process_job().expect("job");
        let mut in_job = 0;
        // SAFETY: both handles are valid; IsProcessInJob writes one BOOL.
        let ok = unsafe {
            windows_sys::Win32::System::JobObjects::IsProcessInJob(
                tree.child_mut().as_raw_handle() as _,
                job.handle(),
                &mut in_job,
            )
        };
        tree.terminate(Duration::from_secs(5));
        assert_ne!(ok, 0, "IsProcessInJob failed");
        assert_eq!(
            in_job, 0,
            "the tree must be free to outlive Observatory when asked"
        );
    }
}

/// S9: the same guarantees on Linux, with real processes (`sleep` and `sh`, no network).
#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    use super::linux;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    fn quiet(mut cmd: Command) -> Command {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd
    }

    fn long_running() -> Command {
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        quiet(cmd)
    }

    /// `sh` with a `sleep` of its own: a parent with a child, like `ollama serve` and a runner.
    fn parent_with_child(script: &str) -> Command {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script]);
        quiet(cmd)
    }

    fn wait_until(what: &str, within: Duration, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + within;
        while !done() {
            assert!(Instant::now() < deadline, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn stat_of(pid: u32) -> Option<(char, u32)> {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|s| linux::state_and_group(&s))
    }

    /// Running (not ended, and not a zombie waiting to be reaped).
    fn running(pid: u32) -> bool {
        stat_of(pid).is_some_and(|(state, _)| state != 'Z' && state != 'X')
    }

    #[test]
    fn stat_lines_are_read_after_the_program_name() {
        assert_eq!(
            linux::state_and_group("42 (sleep) S 1 42 42 0 -1"),
            Some(('S', 42))
        );
        // A program name with spaces and brackets of its own.
        assert_eq!(
            linux::state_and_group("7 (a b) (c)) Z 1 99 99 0"),
            Some(('Z', 99))
        );
        assert_eq!(linux::state_and_group("garbage"), None);
    }

    #[test]
    fn supervised_children_lead_a_process_group_of_their_own() {
        let mut child = super::spawn_supervised(&mut long_running()).expect("spawn");
        let pid = child.id();
        let group = stat_of(pid).map(|(_, g)| g);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(group, Some(pid), "the child leads its own group");
        assert_ne!(stat_of(std::process::id()).map(|(_, g)| g), Some(pid));
    }

    #[test]
    fn a_child_started_from_a_thread_that_ends_keeps_running() {
        // PR_SET_PDEATHSIG fires when the *thread* that started the child ends; every child is
        // started from the long-lived spawner thread, so a short-lived caller is harmless.
        let mut child = std::thread::spawn(|| super::spawn_supervised(&mut long_running()))
            .join()
            .unwrap()
            .expect("spawn");
        std::thread::sleep(Duration::from_millis(500));
        let alive = child.try_wait().unwrap().is_none();
        let _ = child.kill();
        let _ = child.wait();
        assert!(alive, "the child outlived the thread that asked for it");
    }

    #[test]
    fn terminating_a_tree_ends_its_children_too() {
        let mut tree = super::spawn_tree(&mut parent_with_child("sleep 30 & wait")).expect("spawn");
        wait_until("sh starts sleep", Duration::from_secs(5), || {
            tree.active_processes() == Some(2)
        });
        assert!(
            tree.terminate(Duration::from_secs(5)),
            "the first process ended"
        );
        wait_until(
            "every process in the tree ends",
            Duration::from_secs(5),
            || tree.active_processes() == Some(0),
        );
    }

    #[test]
    fn a_tree_that_ignores_sigterm_gets_sigkill_after_the_grace_time() {
        // `trap '' TERM` is inherited by the sleep, so only SIGKILL can end either of them.
        let mut tree = super::spawn_tree(&mut parent_with_child("trap '' TERM; sleep 30 & wait"))
            .expect("spawn");
        wait_until("sh starts sleep", Duration::from_secs(5), || {
            tree.active_processes() == Some(2)
        });
        let started = Instant::now();
        assert!(tree.terminate(Duration::from_secs(2)));
        assert!(
            started.elapsed() >= Duration::from_millis(900),
            "SIGTERM was given its grace time first"
        );
        wait_until(
            "every process in the tree ends",
            Duration::from_secs(5),
            || tree.active_processes() == Some(0),
        );
    }

    #[test]
    fn a_tree_dropped_without_stopping_is_still_killed() {
        let tree = super::spawn_tree(&mut parent_with_child("sleep 30 & wait")).expect("spawn");
        let pid = tree.id();
        wait_until("sh starts sleep", Duration::from_secs(5), || {
            linux::group_members(pid) == Some(2)
        });
        drop(tree);
        wait_until(
            "the dropped tree's processes end",
            Duration::from_secs(5),
            || linux::group_members(pid) == Some(0),
        );
    }

    #[test]
    fn a_tree_cannot_be_released_on_linux_and_ends_instead() {
        let tree = super::spawn_tree(&mut long_running()).expect("spawn");
        let pid = tree.id();
        let err = tree.release().expect_err("release is refused on Linux");
        assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
        wait_until("the tree ends", Duration::from_secs(5), || !running(pid));
    }

    #[test]
    fn exited_reports_the_code_without_reaping() {
        let mut tree = super::spawn_tree(&mut parent_with_child("exit 3")).expect("spawn");
        wait_until("sh exits", Duration::from_secs(5), || {
            tree.exited().is_some()
        });
        // Asked again: still known, because the first answer did not reap the process.
        assert_eq!(tree.exited(), Some(Some(3)));
        assert!(tree.terminate(Duration::from_secs(1)));
    }

    /// Run by [`a_crash_of_observatory_kills_its_children`] in a second copy of this test
    /// binary: starts a supervised child and a tree, prints their ids, then waits to be killed.
    /// Does nothing in a normal test run.
    #[test]
    fn crash_helper() {
        if std::env::var_os("OBSERVATORY_CHILD_CRASH_HELPER").is_none() {
            return;
        }
        let child = super::spawn_supervised(&mut long_running()).expect("spawn");
        let tree = super::spawn_tree(&mut long_running()).expect("spawn tree");
        println!("OBSERVATORY-CHILD-PIDS {} {}", child.id(), tree.id());
        std::thread::sleep(Duration::from_secs(60));
        drop((child, tree));
    }

    #[test]
    fn a_crash_of_observatory_kills_its_children() {
        // A stand-in for Observatory (this test binary, running only `crash_helper`) is killed
        // with SIGKILL, so none of our clean-up runs: the kernel must end its children.
        let mut helper = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "child::linux_tests::crash_helper", "--nocapture"])
            .args(["--test-threads", "1"])
            .env("OBSERVATORY_CHILD_CRASH_HELPER", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start the helper");
        let out = helper.stdout.take().unwrap();
        let mut pids = Vec::new();
        for line in BufReader::new(out).lines() {
            let line = line.expect("helper output");
            // The test harness may print "test … ... " on the same line first.
            if let Some((_, rest)) = line.split_once("OBSERVATORY-CHILD-PIDS ") {
                pids = rest
                    .split_whitespace()
                    .map(|p| p.parse::<u32>().unwrap())
                    .collect();
                break;
            }
        }
        assert_eq!(pids.len(), 2, "the helper reported its children");
        assert!(pids.iter().all(|p| running(*p)));
        helper.kill().expect("kill the helper");
        helper.wait().unwrap();
        for pid in pids {
            wait_until(
                "a child of the killed helper ends",
                Duration::from_secs(5),
                || !running(pid),
            );
        }
    }
}
