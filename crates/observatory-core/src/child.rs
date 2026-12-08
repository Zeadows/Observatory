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

use std::io;
use std::process::{Child, Command};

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

#[cfg(windows)]
pub(crate) mod windows {
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    /// An owned kill-on-close job object. Dropping it kills every process assigned to it.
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
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: `info` is a valid, correctly sized JOBOBJECT_EXTENDED_LIMIT_INFORMATION.
            let ok = unsafe {
                SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(job)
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
}
