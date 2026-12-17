//! Shared by the service tests: the fake Ollama (see `diag/fake_ollama.rs`) and a temporary data
//! folder. Never talks to the real Ollama.

pub use crate::diag::fake_ollama::*;
use observatory_chats::now_iso;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// A fresh chat folder, removed when the test ends.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "observatory-chat-test-{}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed),
            now_iso().replace([':', '.'], "-")
        ));
        Self(dir)
    }

    /// A fresh folder under the workspace's `target/test-tmp`: Developer mode refuses the
    /// system temp folder (it is inside AppData), so file tool tests use this one.
    pub fn in_workspace() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp");
        let dir = std::path::absolute(base.join(format!(
            "dev-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed),
        )))
        .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // S9: `absolute` keeps `..` outside Windows; Developer mode stores a folder's real path,
        // so the tests use that spelling too.
        #[cfg(not(windows))]
        let dir = std::fs::canonicalize(&dir).unwrap();
        Self(dir)
    }
}

/// Review 2026-12-09 (03 F8, R10): with `OBSERVATORY_REQUIRE_SYMLINK_TESTS=1` (CI and the
/// release checklist) a link test that cannot make its link FAILS instead of skipping.
pub fn links_required() -> bool {
    std::env::var("OBSERVATORY_REQUIRE_SYMLINK_TESTS").is_ok_and(|v| v.trim() == "1")
}

/// Records a link test that could not run: a failure under [`links_required`], else a
/// visible "SKIPPED" line.
pub fn link_test_skipped(what: &str) {
    assert!(
        !links_required(),
        "{what}: the link could not be made, and OBSERVATORY_REQUIRE_SYMLINK_TESTS=1 forbids skipping"
    );
    eprintln!("SKIPPED: {what}: the link could not be made here");
}

/// A junction at `link` pointing to the folder `target`, made with `mklink /J` (no special
/// rights needed, unlike a symbolic link). False when it can't be made.
#[cfg(windows)]
pub fn junction(link: &std::path::Path, target: &std::path::Path) -> bool {
    std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .is_ok_and(|o| o.status.success())
}

/// S9: Linux has no junctions; the nearest thing, a symbolic link to the folder, stands in
/// (any user may make one).
#[cfg(unix)]
pub fn junction(link: &std::path::Path, target: &std::path::Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

/// Final review §6: with `OBSERVATORY_REQUIRE_JUNCTION_TESTS=1` (set by `scripts/check.ps1`
/// when it could make a junction here, which needs no special rights) a junction test that
/// can't make its junction FAILS instead of skipping, so a passing gate means every junction
/// assertion ran. [`links_required`] implies it.
pub fn junctions_required() -> bool {
    links_required()
        || std::env::var("OBSERVATORY_REQUIRE_JUNCTION_TESTS").is_ok_and(|v| v.trim() == "1")
}

/// [`junction`] that fails the test when it can't be made under [`junctions_required`].
pub fn junction_or_skip(link: &std::path::Path, target: &std::path::Path, what: &str) -> bool {
    let made = junction(link, target);
    if !made {
        assert!(
            !junctions_required(),
            "{what}: the junction could not be made, and OBSERVATORY_REQUIRE_JUNCTION_TESTS=1 forbids skipping"
        );
        link_test_skipped(what);
    }
    made
}

/// A file symbolic link (on Windows it needs Developer Mode or the symlink privilege). False, after
/// [`link_test_skipped`], when it can't be made.
pub fn file_symlink_or_skip(target: &std::path::Path, link: &std::path::Path, what: &str) -> bool {
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link);
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    match made {
        Ok(()) => true,
        Err(e) => {
            link_test_skipped(&format!("{what} ({e})"));
            false
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// F5: pauses at named points in the code under test, keyed by a folder so tests running in
/// parallel never meet. A hook runs once, on the thread that reaches the point.
pub mod pauses {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    type Hook = Box<dyn FnOnce() + Send>;
    static HOOKS: Mutex<Vec<(&'static str, PathBuf, Hook)>> = Mutex::new(Vec::new());

    pub fn set(point: &'static str, folder: &Path, hook: impl FnOnce() + Send + 'static) {
        HOOKS
            .lock()
            .unwrap()
            .push((point, folder.to_path_buf(), Box::new(hook)));
    }

    pub fn hit(point: &str, folder: &Path) {
        let hook = {
            let mut hooks = HOOKS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            hooks
                .iter()
                .position(|(p, f, _)| *p == point && f == folder)
                .map(|i| hooks.remove(i).2)
        };
        if let Some(hook) = hook {
            hook();
        }
    }
}
