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
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
