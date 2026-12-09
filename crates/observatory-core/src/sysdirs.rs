//! Windows' own folders, asked of Windows itself rather than read from environment variables
//! (`SystemRoot` and friends can be changed by whoever starts Observatory). S8b review: the
//! one-click Ollama install starts `curl.exe` from [`system_directory`].

use std::path::PathBuf;

/// `C:\Windows\System32` (GetSystemDirectoryW), or `None` when Windows doesn't say.
pub fn system_directory() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        windows::ask(windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// `C:\Windows` (GetSystemWindowsDirectoryW: the shared one, also under Terminal Services),
/// or `None` when Windows doesn't say.
pub fn windows_directory() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        windows::ask(windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
mod windows {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;

    /// Calls one of the "give me a folder" functions: `f(buffer, size)` returns the length
    /// written (without the terminator), the size needed when the buffer is too small, or 0.
    pub fn ask(f: unsafe extern "system" fn(*mut u16, u32) -> u32) -> Option<PathBuf> {
        let mut buf = vec![0u16; 260];
        for _ in 0..2 {
            let size = u32::try_from(buf.len()).ok()?;
            // SAFETY: `buf` is a writable buffer of `size` UTF-16 units.
            let n = unsafe { f(buf.as_mut_ptr(), size) } as usize;
            if n == 0 {
                return None;
            }
            if n < buf.len() {
                let path = PathBuf::from(OsString::from_wide(&buf[..n]));
                return path.is_absolute().then_some(path);
            }
            buf = vec![0u16; n + 1];
        }
        None
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn windows_names_its_own_folders() {
        let sys = system_directory().expect("System32");
        let win = windows_directory().expect("Windows");
        assert!(sys.is_absolute() && win.is_absolute());
        assert!(sys.join("kernel32.dll").is_file(), "{}", sys.display());
        assert!(
            sys.starts_with(&win),
            "{} under {}",
            sys.display(),
            win.display()
        );
        assert!(
            sys.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("System32"))
        );
    }
}
