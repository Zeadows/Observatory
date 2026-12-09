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
    #[cfg(not(windows))]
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
    #[cfg(not(windows))]
    {
        Ok(OwnedTree {
            child: command.spawn()?,
        })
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
        self.child.try_wait().ok().flatten().map(|s| s.code())
    }

    /// Ends the whole tree and waits (bounded) for the first process to be gone.
    pub fn terminate(&mut self, wait: Duration) -> bool {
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

    /// Lets the tree outlive Observatory: the job stops being kill-on-close and its handle is
    /// closed. Used only when the owner turned "Stop local AI when Observatory closes" off.
    /// Returns the first process's handle (dropping it does not end the process).
    pub fn release(mut self) -> io::Result<Child> {
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            job.set_kill_on_close(false)?;
        }
        Ok(self.child)
    }

    /// How many processes the tree has now (Windows only; `None` elsewhere or on failure).
    pub fn active_processes(&self) -> Option<u32> {
        #[cfg(windows)]
        {
            self.job.as_ref().and_then(windows::Job::active_processes)
        }
        #[cfg(not(windows))]
        {
            None
        }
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
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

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
        wait_until("cmd starts ping", || tree.active_processes() == Some(2));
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
