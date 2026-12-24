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
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

const KEY_LEN: usize = 32;
type Key = [u8; KEY_LEN];

/// The key and where it is kept.
pub struct SealKey {
    file: PathBuf,
    loaded: Mutex<Option<Key>>,
}

/// Never the key itself.
impl std::fmt::Debug for SealKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealKey")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl SealKey {
    pub fn new(file: PathBuf) -> Self {
        Self {
            file,
            loaded: Mutex::default(),
        }
    }

    /// The key in the file: `None` when there is no file or it isn't a key (a link never is).
    /// Any other trouble is an error, and may be over in a moment.
    fn read(&self) -> io::Result<Option<Key>> {
        match std::fs::symlink_metadata(&self.file) {
            Ok(m) if m.is_file() && m.len() == KEY_LEN as u64 => {
                Ok(std::fs::read(&self.file)?.try_into().ok())
            }
            Ok(m) if m.is_dir() => Err(io::Error::other("a folder is in its place")),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn loaded(&self) -> MutexGuard<'_, Option<Key>> {
        self.loaded.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The key, or `None` when there is none (then no seal is valid).
    fn existing(&self) -> Option<Key> {
        let mut loaded = self.loaded();
        if loaded.is_none() {
            *loaded = self.read().ok().flatten();
        }
        *loaded
    }

    /// The key, made now when there is none or the file is not one. The lock is held until the
    /// new one is in place, and a file that just can't be read now is never replaced.
    fn or_new(&self) -> io::Result<Key> {
        let mut loaded = self.loaded();
        if loaded.is_none() {
            *loaded = self.read()?;
        }
        if let Some(key) = *loaded {
            return Ok(key);
        }
        let mut key = [0u8; KEY_LEN];
        observatory_core::random::fill(&mut key)?;
        // Written whole beside it, then put in its place in one step.
        let new = self.file.with_extension("key.new");
        match std::fs::remove_file(&new) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&new)?;
        file.write_all(&key)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&new, &self.file)?;
        *loaded = Some(key);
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

    #[test]
    fn the_key_never_shows_in_debug_text() {
        let dir = TempDir::in_workspace();
        let key = SealKey::new(dir.0.join("plugins.key"));
        key.ready().unwrap();
        let bytes = format!("{:?}", key.existing().unwrap());
        let text = format!("{key:?}");
        assert!(
            text.contains("plugins.key") && !text.contains(&bytes),
            "{text}"
        );
    }

    #[test]
    fn two_first_uses_at_once_make_one_key() {
        for _ in 0..20 {
            let dir = TempDir::in_workspace();
            let key = SealKey::new(dir.0.join("plugins.key"));
            let start = std::sync::Barrier::new(8);
            let seals: Vec<_> = std::thread::scope(|scope| {
                let all: Vec<_> = (0..8)
                    .map(|_| {
                        scope.spawn(|| {
                            start.wait();
                            key.seal("a")
                        })
                    })
                    .collect();
                all.into_iter().map(|t| t.join().unwrap()).collect()
            });
            for seal in seals {
                assert!(key.holds("a", &seal.expect("a key")));
            }
        }
    }

    /// Another program has the file open for a moment: that is no reason for a new key.
    #[cfg(windows)]
    #[test]
    fn a_key_that_cannot_be_read_now_is_not_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        const SHARE_DELETE: u32 = 4;
        let dir = TempDir::in_workspace();
        let file = dir.0.join("plugins.key");
        let seal = SealKey::new(file.clone()).seal("a").unwrap();
        let busy = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(SHARE_DELETE)
            .open(&file)
            .unwrap();
        let key = SealKey::new(file);
        assert!(key.ready().is_err());
        assert!(!key.holds("a", &seal));
        drop(busy);
        assert!(key.holds("a", &seal), "the same key as before");
    }
}
