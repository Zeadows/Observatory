//! H2: the only code in `dev/` that changes the disk. Every change is made through a handle that
//! was opened once and checked ([`win_fs::describe`]), or inside a folder that is held open
//! while the change is made, so a folder on the way can't be swapped for a link or junction
//! between the check and the change (the same rule as the read tools, review 03 F6 / R8).
//!
//! - **Windows.** A held folder handle (from [`win_fs::open_no_follow`], shared for reading and
//!   writing but not for deleting) stops that folder being renamed, deleted or replaced while it
//!   is open. New files are created with `CREATE_NEW` and `FILE_FLAG_OPEN_REPARSE_POINT`, so an
//!   existing name (a link included) is never opened or followed. Deleting and renaming go
//!   through the item's own handle (`SetFileInformationByHandle`), opened without following a
//!   link and checked to be exactly the expected path first.
//! - **Linux.** Everything is relative to the held folder's descriptor (`openat` with
//!   `O_CREAT | O_EXCL | O_NOFOLLOW`, `mkdirat`, `unlinkat`, `renameat2` with
//!   `RENAME_NOREPLACE`), so the folder that was checked is the folder that changes.
//!
//! Nothing here decides whether a change is allowed: `dev/edits.rs` checks the paths with the
//! folder rules and the permission engine decides every call before this runs.

use crate::win_fs::{self, Opened};
use std::io::{self, Seek, Write};
use std::path::Path;

/// Opens an existing file for reading and writing, without following a link in its last part.
/// The caller checks the handle (final path, link, attributes) before writing through it.
pub fn open_for_write(path: &Path) -> io::Result<Opened> {
    #[cfg(windows)]
    {
        windows::open_for_write(path)
    }
    #[cfg(target_os = "linux")]
    {
        linux::open_for_write(path)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = path;
        Err(unsupported())
    }
}

/// Replaces the whole content of a file opened by [`open_for_write`].
pub fn rewrite(opened: &mut Opened, bytes: &[u8]) -> io::Result<()> {
    opened.file.set_len(0)?;
    opened.file.rewind()?;
    opened.file.write_all(bytes)?;
    opened.file.flush()?;
    opened.file.sync_all()
}

/// Opens the source to verify before removing or renaming it.
pub fn open_for_remove(path: &Path) -> io::Result<Opened> {
    #[cfg(windows)]
    {
        windows::open_for_remove(path)
    }
    #[cfg(not(windows))]
    {
        win_fs::open_no_follow(path)
    }
}

/// Creates the file `name` inside the folder held open as `parent` (whose path is
/// `parent_path`). Fails when anything already has that name, a link included.
pub fn create_file_at(parent: &Opened, parent_path: &Path, name: &str) -> io::Result<Opened> {
    check_name(name)?;
    #[cfg(windows)]
    {
        let _ = parent;
        windows::create_new(&parent_path.join(name))
    }
    #[cfg(target_os = "linux")]
    {
        let _ = parent_path;
        linux::create_file_at(parent, name)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (parent, parent_path);
        Err(unsupported())
    }
}

/// Creates the folder `name` inside the folder held open as `parent`.
pub fn create_dir_at(parent: &Opened, parent_path: &Path, name: &str) -> io::Result<()> {
    check_name(name)?;
    #[cfg(windows)]
    {
        // The parent is held open (no delete sharing), so it is still the folder that was
        // checked; `CreateDirectoryW` never follows an existing name.
        let _ = parent;
        std::fs::create_dir(parent_path.join(name))
    }
    #[cfg(target_os = "linux")]
    {
        let _ = parent_path;
        linux::mkdir_at(parent, name)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (parent, parent_path);
        Err(unsupported())
    }
}

/// Removes the file (or, with `dir`, the empty folder) `name` inside the folder held open as
/// `parent`. On Windows the item is opened without following a link and must be exactly
/// `parent_path\name` before it is removed through its own handle.
pub fn remove_at(parent: &Opened, parent_path: &Path, name: &str, dir: bool) -> io::Result<()> {
    check_name(name)?;
    #[cfg(windows)]
    {
        let _ = parent;
        windows::remove(&parent_path.join(name), dir)
    }
    #[cfg(target_os = "linux")]
    {
        let _ = parent_path;
        linux::unlink_at(parent, name, dir)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (parent, parent_path, dir);
        Err(unsupported())
    }
}

/// Removes a source that was checked through the same handle.
pub fn remove_checked(parent: &Opened, name: &str, source: Opened) -> io::Result<()> {
    check_name(name)?;
    #[cfg(windows)]
    {
        let _ = parent;
        windows::remove_opened(source)
    }
    #[cfg(target_os = "linux")]
    {
        linux::verify_entry(parent, name, &source)?;
        linux::unlink_at(parent, name, source.dir)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (parent, source);
        Err(unsupported())
    }
}

/// Moves `name` from the folder held as `from_parent` to `to_name` in the folder held as
/// `to_parent`. Never replaces anything that already has the new name.
pub fn rename_at(
    from_parent: &Opened,
    name: &str,
    source: &Opened,
    to_parent: &Opened,
    to_parent_path: &Path,
    to_name: &str,
) -> io::Result<()> {
    check_name(name)?;
    check_name(to_name)?;
    #[cfg(windows)]
    {
        let _ = (from_parent, to_parent);
        windows::rename(source, &to_parent_path.join(to_name))
    }
    #[cfg(target_os = "linux")]
    {
        let _ = to_parent_path;
        linux::verify_entry(from_parent, name, source)?;
        linux::rename_at(from_parent, name, to_parent, to_name)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (from_parent, source, to_parent, to_parent_path, to_name);
        Err(unsupported())
    }
}

/// A single name: no separators, not `.` or `..`, not empty. (The folder rules in
/// `dev/edits.rs` check names first; this is the last line.)
fn check_name(name: &str) -> io::Result<()> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a single file or folder name",
        ));
    }
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "changing files is supported on Windows and Linux only",
    )
}

#[cfg(windows)]
mod windows {
    use super::{Opened, win_fs};
    use std::fs::OpenOptions;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;

    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_SHARE_READ: u32 = 0x1;
    const DELETE: u32 = 0x0001_0000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const GENERIC_READ: u32 = 0x8000_0000;
    /// `FILE_INFO_BY_HANDLE_CLASS`: `FileRenameInfo`, `FileDispositionInfo`.
    const FILE_RENAME_INFO: i32 = 3;
    const FILE_DISPOSITION_INFO: i32 = 4;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetFileInformationByHandle(
            file: *mut core::ffi::c_void,
            class: i32,
            info: *const core::ffi::c_void,
            size: u32,
        ) -> i32;
    }

    pub fn open_for_write(path: &Path) -> io::Result<Opened> {
        // Other processes can read, but cannot write, delete or rename this file.
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        win_fs::describe(file)
    }

    pub fn create_new(path: &Path) -> io::Result<Opened> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        win_fs::describe(file)
    }

    pub fn open_for_remove(path: &Path) -> io::Result<Opened> {
        let file = OpenOptions::new()
            .access_mode(DELETE | SYNCHRONIZE | FILE_READ_ATTRIBUTES | GENERIC_READ)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        win_fs::describe(file)
    }

    pub fn remove(path: &Path, dir: bool) -> io::Result<()> {
        let opened = open_for_remove(path)?;
        let same = opened
            .final_path
            .as_os_str()
            .eq_ignore_ascii_case(path.as_os_str());
        if opened.link || !same {
            return Err(io::Error::other("reached through a link"));
        }
        if opened.dir != dir {
            return Err(io::Error::other(if dir {
                "not a folder"
            } else {
                "not a file"
            }));
        }
        remove_opened(opened)
    }

    pub fn remove_opened(opened: Opened) -> io::Result<()> {
        let delete: u8 = 1; // FILE_DISPOSITION_INFO { DeleteFile: TRUE }
        // SAFETY: the handle is open with DELETE access for the duration of the call; `delete`
        // is a one-byte FILE_DISPOSITION_INFO that outlives the call.
        let ok = unsafe {
            SetFileInformationByHandle(
                opened.file.as_raw_handle(),
                FILE_DISPOSITION_INFO,
                (&raw const delete).cast(),
                1,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // Removed when the handle closes.
        drop(opened);
        Ok(())
    }

    pub fn rename(opened: &Opened, to: &Path) -> io::Result<()> {
        let name: Vec<u16> = to.as_os_str().encode_wide().collect();
        // FILE_RENAME_INFO on 64-bit Windows: ReplaceIfExists (a BOOLEAN in a 4-byte union) at
        // 0, RootDirectory (a handle) at 8, FileNameLength (bytes) at 16, FileName at 20.
        // u64 storage keeps it 8-byte aligned.
        let name_bytes = name.len() * 2;
        let size = 20 + name_bytes + 2;
        let mut store = vec![0u64; size.div_ceil(8)];
        {
            // SAFETY: `store` is `size` (or more) initialised bytes; viewed as bytes, which have
            // no alignment or validity requirements, while no other borrow is alive.
            let b: &mut [u8] = unsafe {
                std::slice::from_raw_parts_mut(store.as_mut_ptr().cast::<u8>(), store.len() * 8)
            };
            // ReplaceIfExists = FALSE (0) and RootDirectory = NULL (0): already zero.
            let len = u32::try_from(name_bytes).map_err(io::Error::other)?;
            b[16..20].copy_from_slice(&len.to_le_bytes());
            for (i, unit) in name.iter().enumerate() {
                b[20 + i * 2..22 + i * 2].copy_from_slice(&unit.to_le_bytes());
            }
        }
        let total = u32::try_from(size).map_err(io::Error::other)?;
        // SAFETY: the handle is open with DELETE access; `store` holds a valid
        // FILE_RENAME_INFO of `total` bytes and outlives the call.
        let ok = unsafe {
            SetFileInformationByHandle(
                opened.file.as_raw_handle(),
                FILE_RENAME_INFO,
                store.as_ptr().cast(),
                total,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{Opened, win_fs};
    use std::ffi::CString;
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::os::unix::io::{AsRawFd, FromRawFd};
    use std::path::Path;

    fn c_name(name: &str) -> io::Result<CString> {
        CString::new(name).map_err(|_| io::Error::other("a name with a NUL in it"))
    }

    fn check(rc: libc::c_int) -> io::Result<()> {
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub fn open_for_write(path: &Path) -> io::Result<Opened> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC)
            .open(path)?;
        win_fs::describe(file)
    }

    pub fn create_file_at(parent: &Opened, name: &str) -> io::Result<Opened> {
        let n = c_name(name)?;
        // SAFETY: `parent.file` is an open folder descriptor and `n` a NUL-terminated name;
        // O_EXCL with O_CREAT never opens an existing name, and O_NOFOLLOW never a link.
        let fd = unsafe {
            libc::openat(
                parent.file.as_raw_fd(),
                n.as_ptr(),
                libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_RDWR | libc::O_CLOEXEC,
                0o644 as libc::c_uint,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fd` was just opened and is owned by nothing else.
        let file = unsafe { File::from_raw_fd(fd) };
        win_fs::describe(file)
    }

    pub fn mkdir_at(parent: &Opened, name: &str) -> io::Result<()> {
        let n = c_name(name)?;
        // SAFETY: an open folder descriptor and a NUL-terminated name.
        check(unsafe { libc::mkdirat(parent.file.as_raw_fd(), n.as_ptr(), 0o755) })
    }

    pub fn verify_entry(parent: &Opened, name: &str, opened: &Opened) -> io::Result<()> {
        let name = c_name(name)?;
        let handle = opened.file.metadata()?;
        let mut entry = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: the parent and name remain valid, and fstatat initialises entry on success.
        check(unsafe {
            libc::fstatat(
                parent.file.as_raw_fd(),
                name.as_ptr(),
                entry.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        })?;
        // SAFETY: fstatat succeeded above.
        let entry = unsafe { entry.assume_init() };
        if entry.st_dev != handle.dev() || entry.st_ino != handle.ino() {
            return Err(io::Error::other("the file or folder at this name changed"));
        }
        Ok(())
    }

    pub fn unlink_at(parent: &Opened, name: &str, dir: bool) -> io::Result<()> {
        let n = c_name(name)?;
        let flags = if dir { libc::AT_REMOVEDIR } else { 0 };
        // SAFETY: an open folder descriptor and a NUL-terminated name; unlinkat never follows a
        // link (a link would be removed itself, and the caller refused links already).
        check(unsafe { libc::unlinkat(parent.file.as_raw_fd(), n.as_ptr(), flags) })
    }

    pub fn rename_at(from: &Opened, name: &str, to: &Opened, to_name: &str) -> io::Result<()> {
        let a = c_name(name)?;
        let b = c_name(to_name)?;
        // SAFETY: two open folder descriptors and NUL-terminated names; RENAME_NOREPLACE never
        // replaces an existing name.
        check(unsafe {
            libc::renameat2(
                from.file.as_raw_fd(),
                a.as_ptr(),
                to.file.as_raw_fd(),
                b.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        })
    }
}
