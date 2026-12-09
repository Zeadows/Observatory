//! Test-only fault injection for [`crate::write_atomic`]: a simulated crash between writing
//! the temporary file and renaming it, or a write that fails as a full or refused disk would.
//!
//! Compiled only for this crate's own tests and with the `fault-injection` feature (the app
//! turns it on for its tests only, as a dev-dependency feature). A release build has none of
//! this. Faults are keyed by folder, so tests running at the same time in their own temporary
//! folders never see each other's faults.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What a write under the given folder does instead of succeeding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The temporary file is written and flushed, then the "process dies" before the rename:
    /// the temporary file stays behind and the target is untouched. The call returns an error.
    CrashBeforeRename,
    /// Writing the temporary file fails with this kind (`StorageFull`, `PermissionDenied`).
    WriteFails(io::ErrorKind),
}

static FAULTS: Mutex<Vec<(PathBuf, Fault)>> = Mutex::new(Vec::new());

/// Makes every [`crate::write_atomic`] to a file inside `dir` hit `fault`, until the guard is
/// dropped.
pub fn inject(dir: &Path, fault: Fault) -> FaultGuard {
    let dir = dir.to_owned();
    lock().push((dir.clone(), fault));
    FaultGuard(dir)
}

/// Removes its fault when dropped.
#[must_use = "the fault is removed when the guard is dropped"]
pub struct FaultGuard(PathBuf);

impl Drop for FaultGuard {
    fn drop(&mut self) {
        lock().retain(|(dir, _)| dir != &self.0);
    }
}

fn lock() -> std::sync::MutexGuard<'static, Vec<(PathBuf, Fault)>> {
    FAULTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The fault for a write to `path`, if one was injected for a folder that holds it.
pub(crate) fn for_path(path: &Path) -> Option<Fault> {
    lock()
        .iter()
        .find(|(dir, _)| path.starts_with(dir))
        .map(|(_, f)| *f)
}

/// The error a simulated fault returns, with the plain text Windows would give.
pub(crate) fn error(kind: io::ErrorKind) -> io::Error {
    let text = match kind {
        io::ErrorKind::StorageFull => "There is not enough space on the disk. (os error 112)",
        io::ErrorKind::PermissionDenied => "Access is denied. (os error 5)",
        _ => "The write failed (simulated)",
    };
    io::Error::new(kind, text)
}
