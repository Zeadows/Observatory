//! Small file-system facts the path rules need that stable `std` does not give on Windows:
//! a file's hard-link count, and its attribute bits (hidden, system, link, cloud placeholder).
//!
//! Everything here reads metadata only; nothing opens a file for writing or follows a link.

use std::fs::Metadata;
use std::io;
use std::path::Path;

#[cfg(windows)]
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
#[cfg(windows)]
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
#[cfg(windows)]
const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
#[cfg(windows)]
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x4_0000;
#[cfg(windows)]
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;

/// A symbolic link, a junction or any other reparse point (Windows), or a symlink elsewhere.
/// `meta` must come from `symlink_metadata` (it must not follow the link).
pub fn is_link(meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Hidden or system (Windows attributes), so never listed or read.
pub fn is_hidden_or_system(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

/// A cloud placeholder (OneDrive and the like): reading it would download it from the internet.
pub fn is_offline(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes()
            & (FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

/// How many names (hard links) the file at `path` has. Call it only after `symlink_metadata`
/// showed a plain file, so opening it cannot follow a link.
pub fn hard_link_count(path: &Path) -> io::Result<u64> {
    #[cfg(windows)]
    {
        windows::link_count(path)
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(std::fs::symlink_metadata(path)?.nlink())
    }
}

#[cfg(windows)]
mod windows {
    use std::fs::File;
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;

    /// `BY_HANDLE_FILE_INFORMATION` (fileapi.h): thirteen 32-bit fields.
    #[repr(C)]
    #[derive(Default)]
    struct ByHandleFileInformation {
        attributes: u32,
        creation_time: [u32; 2],
        last_access_time: [u32; 2],
        last_write_time: [u32; 2],
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(
            file: *mut core::ffi::c_void,
            info: *mut ByHandleFileInformation,
        ) -> i32;
    }

    pub fn link_count(path: &Path) -> io::Result<u64> {
        // Read access only; std opens files without FILE_FLAG_OPEN_REPARSE_POINT, which is why
        // the caller checks for links first.
        let file = File::open(path)?;
        let mut info = ByHandleFileInformation::default();
        // SAFETY: `file` is an open handle for the duration of the call and `info` is a valid,
        // correctly sized and aligned `BY_HANDLE_FILE_INFORMATION` the call writes into.
        let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(u64::from(info.number_of_links))
    }
}

/// Bytes free for this user on the volume holding `path` (which must exist), or `None` when
/// Windows can't say. S3 checks this before a backup, a restore or an import writes anything.
pub fn free_space(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        windows_space::free_bytes(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// Whether `path` is on a network drive (a mapped letter: `GetDriveTypeW` says
/// `DRIVE_REMOTE`). UNC paths are refused before this is asked.
pub fn is_network_drive(path: &Path) -> bool {
    #[cfg(windows)]
    {
        windows_space::is_remote(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

#[cfg(windows)]
mod windows_space {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Path};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            dir: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
        fn GetDriveTypeW(root: *const u16) -> u32;
    }

    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    pub fn free_bytes(path: &Path) -> Option<u64> {
        let w = wide(path);
        let mut free = 0u64;
        let mut total = 0u64;
        let mut all_free = 0u64;
        // SAFETY: `w` is a NUL-terminated UTF-16 string alive for the call; the three outputs
        // are valid, aligned u64s the call writes into.
        let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, &mut all_free) };
        (ok != 0).then_some(free)
    }

    pub fn is_remote(path: &Path) -> bool {
        const DRIVE_REMOTE: u32 = 4;
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return false;
        };
        let mut root = prefix.as_os_str().to_owned();
        root.push("\\");
        let w = wide(Path::new(&root));
        // SAFETY: `w` is a NUL-terminated UTF-16 string alive for the call.
        unsafe { GetDriveTypeW(w.as_ptr()) == DRIVE_REMOTE }
    }
}
