//! Random bytes from the operating system, for keys.

use std::io;

/// Fills `out` with bytes nobody can predict. An error leaves nothing usable in it.
pub fn fill(out: &mut [u8]) -> io::Result<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Security::Cryptography::{
            BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
        };
        let len = u32::try_from(out.len()).map_err(io::Error::other)?;
        // SAFETY: `out` is writable for exactly `len` bytes; with this flag the algorithm handle
        // must be null.
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                out.as_mut_ptr(),
                len,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status < 0 {
            return Err(io::Error::other("Windows gave no random bytes"));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")?.read_exact(out)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_fills_and_never_repeats() {
        let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
        super::fill(&mut a).unwrap();
        super::fill(&mut b).unwrap();
        assert_ne!(a, b);
        assert_ne!(a, [0u8; 32]);
    }
}
