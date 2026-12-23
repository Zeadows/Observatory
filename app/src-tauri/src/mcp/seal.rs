//! The seal on a stored plug-in: proof that this copy of Observatory wrote it after your
//! confirmation.
//!
//! `settings.json` is an ordinary file. Without a seal, an entry copied from another PC, taken
//! out of a backup by hand or typed in could say it was enabled and that its tools run without
//! asking. The seal is an HMAC-SHA-256 over everything that was confirmed, with a random key
//! kept in the data folder (`plugins.key`), made when it is first needed and never part of a
//! backup, an export or the log. A missing or wrong seal means: switched off, and every "run
//! without asking" is "ask" again.
//!
//! **What this does not say.** A program that already runs as you can read the key and make a
//! seal, and it could change Observatory itself just as well. An older entry you confirmed on
//! this PC keeps its valid seal; its files are still checked by hash before every start.

use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

const KEY_LEN: usize = 32;
type Key = [u8; KEY_LEN];

/// The key and where it is kept.
#[derive(Debug)]
pub struct SealKey {
    file: PathBuf,
    loaded: Mutex<Option<Key>>,
}

impl SealKey {
    pub fn new(file: PathBuf) -> Self {
        Self {
            file,
            loaded: Mutex::default(),
        }
    }

    fn read(&self) -> Option<Key> {
        let plain = std::fs::symlink_metadata(&self.file)
            .is_ok_and(|m| m.is_file() && m.len() == KEY_LEN as u64);
        plain
            .then(|| std::fs::read(&self.file).ok()?.try_into().ok())
            .flatten()
    }

    /// The key, or `None` when there is none yet (then no seal is valid).
    fn existing(&self) -> Option<Key> {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        if loaded.is_none() {
            *loaded = self.read();
        }
        *loaded
    }

    /// The key, made now when there is none or the file is not one.
    fn or_new(&self) -> std::io::Result<Key> {
        if let Some(key) = self.existing() {
            return Ok(key);
        }
        let mut key = [0u8; KEY_LEN];
        observatory_core::random::fill(&mut key)?;
        match std::fs::remove_file(&self.file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&self.file)?;
        file.write_all(&key)?;
        file.sync_all()?;
        *self.loaded.lock().unwrap_or_else(PoisonError::into_inner) = Some(key);
        Ok(key)
    }

    /// Whether seals can be made, checked before you are asked to confirm anything.
    pub fn ready(&self) -> Result<(), String> {
        self.or_new().map(|_| ()).map_err(|e| {
            format!(
                "Observatory could not write the key that protects your plug-in settings ({e}), so nothing was enabled: {}",
                self.file.display()
            )
        })
    }

    /// The seal over `text`; `None` when no key could be made (the entry then reads as off).
    pub fn seal(&self, text: &str) -> Option<String> {
        let key = self.or_new().ok()?;
        Some(
            hmac(&key, text.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        )
    }

    pub fn holds(&self, text: &str, seal: &str) -> bool {
        let Some(key) = self.existing() else {
            return false;
        };
        let right: String = hmac(&key, text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        // Every byte is compared, whatever the first difference is.
        right.len() == seal.len()
            && right
                .bytes()
                .zip(seal.bytes())
                .fold(0, |diff, (a, b)| diff | (a ^ b))
                == 0
    }
}

/// HMAC-SHA-256 (RFC 2104) for a key of at most one block.
fn hmac(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut padded = [0u8; BLOCK];
    padded[..key.len()].copy_from_slice(key);
    let inner = Sha256::new()
        .chain_update(padded.map(|b| b ^ 0x36))
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(padded.map(|b| b ^ 0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// RFC 4231, test cases 1 and 2.
    #[test]
    fn it_is_hmac_sha_256() {
        assert_eq!(
            hex(&hmac(&[0x0b; 20], b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hex(&hmac(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn a_seal_holds_only_for_its_text_and_its_key() {
        let dir = TempDir::in_workspace();
        let file = dir.0.join("plugins.key");
        let key = SealKey::new(file.clone());
        assert!(!key.holds("a", ""), "no key yet");
        assert!(!file.exists(), "reading never makes one");
        let seal = key.seal("a").unwrap();
        assert!(key.holds("a", &seal));
        assert!(!key.holds("b", &seal) && !key.holds("a", "") && !key.holds("a", &seal[1..]));
        // The same key after a restart; another PC's key is another one.
        assert!(SealKey::new(file.clone()).holds("a", &seal));
        std::fs::write(&file, [7u8; KEY_LEN]).unwrap();
        assert!(!SealKey::new(file.clone()).holds("a", &seal));
        // A damaged key file is replaced, and nothing sealed before holds.
        std::fs::write(&file, "short").unwrap();
        let damaged = SealKey::new(file);
        assert!(!damaged.holds("a", &seal));
        damaged.ready().unwrap();
        assert!(!damaged.holds("a", &seal));
        assert!(damaged.holds("a", &damaged.seal("a").unwrap()));
    }

    #[test]
    fn a_key_that_cannot_be_written_is_said() {
        let dir = TempDir::in_workspace();
        let key = SealKey::new(dir.0.join("missing").join("plugins.key"));
        assert!(key.ready().unwrap_err().contains("nothing was enabled"));
        assert_eq!(key.seal("a"), None);
    }
}
