//! Shared by the service tests: the fake Ollama (see `fake_ollama.rs`) and a temporary data
//! folder. Never talks to the real Ollama.

pub use crate::fake_ollama::*;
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
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
