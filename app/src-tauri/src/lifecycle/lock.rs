//! An exclusive OS lock on `<data>/observatory.lock`, held for the life of the process (owner
//! decision D1: protection against two processes writing the same data, independent of the
//! single-instance plugin).
//!
//! `File::try_lock` is `LockFileEx` with an exclusive, fail-immediately lock on Windows (S9:
//! `flock(LOCK_EX | LOCK_NB)` on Linux, the same behaviour). The OS
//! drops the lock when the handle closes, which includes the process ending or crashing, so a
//! stale lock file never blocks a later start: the file stays, the lock does not.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

/// Held while the app runs (managed Tauri state, never dropped before the process ends).
#[derive(Debug)]
pub struct DataLock {
    _file: File,
    path: PathBuf,
}

#[derive(Debug)]
pub enum LockError {
    /// Another process holds the lock: Observatory is already using this data folder.
    Busy,
    /// The lock file could not be opened or locked.
    Io(io::Error),
}

impl DataLock {
    /// Takes the lock on `path`, creating the (empty) file if needed. Never waits.
    pub fn acquire(path: &Path) -> Result<Self, LockError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(LockError::Io)?;
        match file.try_lock() {
            Ok(()) => Ok(Self {
                _file: file,
                path: path.to_owned(),
            }),
            Err(TryLockError::WouldBlock) => Err(LockError::Busy),
            Err(TryLockError::Error(e)) => Err(LockError::Io(e)),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn lock_path() -> (TempDir, PathBuf) {
        let dir = TempDir::new();
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join(crate::paths::LOCK_FILE);
        (dir, path)
    }

    #[test]
    fn a_second_lock_on_the_same_folder_is_refused_until_the_first_is_released() {
        let (dir, path) = lock_path();
        let first = DataLock::acquire(&path).expect("the first lock");
        assert_eq!(first.path(), path);
        assert!(matches!(DataLock::acquire(&path), Err(LockError::Busy)));
        drop(first);
        let again = DataLock::acquire(&path).expect("free again once released");
        drop(again);
        // The file itself stays and does not block anything.
        assert!(path.is_file());
        assert!(DataLock::acquire(&path).is_ok());
        let _ = std::fs::remove_dir_all(&dir.0);
    }

    #[test]
    fn a_lock_file_that_is_a_folder_is_an_error_not_a_busy_lock() {
        let (dir, path) = lock_path();
        std::fs::create_dir_all(&path).unwrap();
        assert!(matches!(DataLock::acquire(&path), Err(LockError::Io(_))));
        let _ = std::fs::remove_dir_all(&dir.0);
    }

    /// Two real processes: this test starts the test binary again, running only
    /// [`child_process_tries_the_lock`], while it holds the lock.
    #[test]
    fn another_process_is_refused_while_this_one_holds_the_lock() {
        let (dir, path) = lock_path();
        let held = DataLock::acquire(&path).unwrap();
        let run_child = || {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "lifecycle::lock::tests::child_process_tries_the_lock",
                    "--ignored",
                    "--nocapture",
                ])
                .env(CHILD_ENV, &path)
                .output()
                .unwrap()
        };
        let out = run_child();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{text}");
        assert!(text.contains("child: busy"), "{text}");
        drop(held);
        let out = run_child();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("child: locked"), "{text}");
        let _ = std::fs::remove_dir_all(&dir.0);
    }

    const CHILD_ENV: &str = "OBSERVATORY_TEST_LOCK_CHILD";

    /// Only meaningful when started by the test above (it passes the lock path); otherwise it
    /// does nothing.
    #[test]
    #[ignore = "run by another_process_is_refused_while_this_one_holds_the_lock"]
    fn child_process_tries_the_lock() {
        let Some(path) = std::env::var_os(CHILD_ENV) else {
            return;
        };
        match DataLock::acquire(Path::new(&path)) {
            Ok(_) => println!("child: locked"),
            Err(LockError::Busy) => println!("child: busy"),
            Err(LockError::Io(e)) => println!("child: error {e}"),
        }
    }
}
