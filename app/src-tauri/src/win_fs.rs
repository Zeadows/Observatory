//! Small file-system facts the path rules need that stable `std` does not give on Windows:
//! a file's hard-link count, and its attribute bits (hidden, system, link, cloud placeholder).
//!
//! Nothing here opens a file for writing or follows a link. (H2's write tools open their own
//! handles in `dev/fsops.rs` and check them through [`describe`].)
//!
//! Review 2026-12-09 (03 F6, R8): [`open_no_follow`] opens a path ONCE without following a link
//! in its last part and reports what the open handle really is (attributes, link count, size
//! and its final path as Windows resolved it). Callers check that, then read through the same
//! handle, so nothing can be swapped between the check and the read. [`list_dir`] lists a
//! folder from its open handle in the same way.
//!
//! S9, Linux: the same facts from the kernel. [`open_no_follow`] opens with `O_NOFOLLOW` (a
//! symlink in the last part is opened as itself with `O_PATH` and reported as `link`), reads
//! what it opened with `fstat`, and takes its final path from `/proc/self/fd/<n>`, so a folder
//! on the way swapped for a symlink shows as a different final path. [`list_dir`] lists the
//! opened folder through `/proc/self/fd/<n>` and reads each entry without following it. Hidden
//! means a name starting with a dot; FIFOs, sockets and device files count
//! as system items. Links are symlinks only (Linux has no junctions or reparse points). Network
//! folders are recognised by their file-system type in `/proc/self/mountinfo` (NFS, SMB/CIFS,
//! SSHFS, GNOME's gvfs and others), without touching the folder. Free space is `statvfs`.

use std::fs::{File, Metadata};
use std::io;
use std::path::{Path, PathBuf};

#[cfg(windows)]
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
#[cfg(windows)]
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
#[cfg(windows)]
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
#[cfg(windows)]
const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
#[cfg(windows)]
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x4_0000;
#[cfg(windows)]
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;

/// Any reparse point (symbolic link, junction, cloud file), from raw attribute bits.
#[cfg(windows)]
fn attrs_link(attributes: u32) -> bool {
    attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(windows)]
fn attrs_hidden_or_system(attributes: u32) -> bool {
    attributes & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
}

#[cfg(windows)]
fn attrs_offline(attributes: u32) -> bool {
    attributes
        & (FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
}

/// A symbolic link, a junction or any other reparse point (Windows), or a symlink elsewhere.
/// `meta` must come from `symlink_metadata` (it must not follow the link).
pub fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_type().is_symlink() || attrs_link(meta.file_attributes())
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// Hidden or system (Windows attributes), so never listed or read. Linux: a FIFO, socket or
/// device file (a hidden name, starting with a dot, is judged from the name).
pub fn is_hidden_or_system(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        attrs_hidden_or_system(meta.file_attributes())
    }
    #[cfg(target_os = "linux")]
    {
        linux::is_special(meta)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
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
        attrs_offline(meta.file_attributes())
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

/// A path opened once, and what the open handle really is.
pub struct Opened {
    pub file: File,
    /// The path Windows resolved for the handle (long names, no `\\?\` prefix).
    pub final_path: PathBuf,
    /// The item is itself a link or other reparse point (opened as itself, not followed).
    pub link: bool,
    pub dir: bool,
    pub hidden_or_system: bool,
    pub offline: bool,
    /// Hard links (names) of the item.
    pub links: u64,
    pub size: u64,
}

/// One entry of a folder listed from the folder's handle. Nothing is opened or followed.
pub struct DirEntryInfo {
    pub name: String,
    pub link: bool,
    pub dir: bool,
    pub hidden_or_system: bool,
    pub offline: bool,
    pub size: u64,
}

impl DirEntryInfo {
    /// Links, hidden or system items and cloud placeholders: never shown or read.
    pub fn is_private(&self) -> bool {
        self.link || self.hidden_or_system || self.offline
    }
}

/// Opens `path` for reading without following a link in its LAST part (a link there is opened
/// as itself and reported as `link`). Folders open too. Earlier parts are resolved by Windows,
/// which is why callers compare [`Opened::final_path`] with what they expected. A network
/// location comes back as an error.
pub fn open_no_follow(path: &Path) -> io::Result<Opened> {
    #[cfg(windows)]
    {
        windows::open_no_follow(path)
    }
    #[cfg(target_os = "linux")]
    {
        linux::open_no_follow(path)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        use std::os::unix::fs::MetadataExt;
        if std::fs::symlink_metadata(path)?.file_type().is_symlink() {
            return Err(io::Error::other("a link"));
        }
        let file = File::open(path)?;
        let meta = file.metadata()?;
        Ok(Opened {
            final_path: std::fs::canonicalize(path)?,
            link: false,
            dir: meta.is_dir(),
            hidden_or_system: false,
            offline: false,
            links: meta.nlink(),
            size: meta.len(),
            file,
        })
    }
}

/// What an already open handle really is, as [`open_no_follow`] reports it (H2: the write
/// tools in `dev/fsops.rs` open their own handles, for writing or creating, and check them the
/// same way).
#[cfg(any(windows, target_os = "linux"))]
pub fn describe(file: File) -> io::Result<Opened> {
    #[cfg(windows)]
    {
        windows::describe(file)
    }
    #[cfg(target_os = "linux")]
    {
        linux::describe(file)
    }
}

/// The entries of the folder open as `dir` (from [`open_no_follow`]), read from its handle.
/// `.` and `..` are left out.
pub fn list_dir(dir: &Opened) -> io::Result<Vec<DirEntryInfo>> {
    list_dir_up_to(dir, usize::MAX)
}

/// [`list_dir`], but reading stops soon after `most` entries (a few more may come back), so a
/// folder with millions of files is not read into memory for a caller that uses only some.
pub fn list_dir_up_to(dir: &Opened, most: usize) -> io::Result<Vec<DirEntryInfo>> {
    #[cfg(windows)]
    {
        windows::list_dir(&dir.file, most)
    }
    #[cfg(target_os = "linux")]
    {
        linux::list_dir(&dir.file, most)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let mut out = Vec::new();
        for e in std::fs::read_dir(&dir.final_path)?.take(most) {
            let e = e?;
            let meta = std::fs::symlink_metadata(e.path())?;
            out.push(DirEntryInfo {
                name: e.file_name().to_string_lossy().into_owned(),
                link: meta.file_type().is_symlink(),
                dir: meta.is_dir(),
                hidden_or_system: false,
                offline: false,
                size: meta.len(),
            });
        }
        Ok(out)
    }
}

#[cfg(windows)]
mod windows {
    use super::{DirEntryInfo, Opened};
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};

    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;
    /// `FILE_INFO_BY_HANDLE_CLASS`: `FileFullDirectoryInfo`, `FileFullDirectoryRestartInfo`.
    const FILE_FULL_DIRECTORY_INFO: i32 = 14;
    const FILE_FULL_DIRECTORY_RESTART_INFO: i32 = 15;
    const ERROR_NO_MORE_FILES: i32 = 18;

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
        fn GetFinalPathNameByHandleW(
            file: *mut core::ffi::c_void,
            path: *mut u16,
            len: u32,
            flags: u32,
        ) -> u32;
        fn GetFileInformationByHandleEx(
            file: *mut core::ffi::c_void,
            class: i32,
            info: *mut core::ffi::c_void,
            size: u32,
        ) -> i32;
    }

    fn info(file: &File) -> io::Result<ByHandleFileInformation> {
        let mut info = ByHandleFileInformation::default();
        // SAFETY: `file` is an open handle for the duration of the call and `info` is a valid,
        // correctly sized and aligned `BY_HANDLE_FILE_INFORMATION` the call writes into.
        let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info)
    }

    pub fn link_count(path: &Path) -> io::Result<u64> {
        // Read access only; std opens files without FILE_FLAG_OPEN_REPARSE_POINT, which is why
        // the caller checks for links first.
        let file = File::open(path)?;
        Ok(u64::from(info(&file)?.number_of_links))
    }

    /// The handle's path as Windows resolved it (normalised, with a drive letter), without the
    /// `\\?\` prefix. A network location is an error.
    fn final_path(file: &File) -> io::Result<PathBuf> {
        let mut buf = vec![0u16; 512];
        loop {
            let len = u32::try_from(buf.len()).map_err(io::Error::other)?;
            // SAFETY: `buf` is valid for `len` u16s and outlives the call; flags 0 means
            // FILE_NAME_NORMALIZED | VOLUME_NAME_DOS. The call writes at most `len` units.
            let n = unsafe {
                GetFinalPathNameByHandleW(file.as_raw_handle(), buf.as_mut_ptr(), len, 0)
            } as usize;
            if n == 0 {
                return Err(io::Error::last_os_error());
            }
            if n >= buf.len() {
                // Too small: `n` is the size needed, including the terminating zero.
                buf.resize(n + 1, 0);
                continue;
            }
            let s = String::from_utf16_lossy(&buf[..n]);
            let Some(rest) = s.strip_prefix(r"\\?\") else {
                return Err(io::Error::other("an unexpected kind of path"));
            };
            if rest
                .get(..4)
                .is_some_and(|p| p.eq_ignore_ascii_case(r"UNC\"))
            {
                return Err(io::Error::other("a network location"));
            }
            return Ok(PathBuf::from(rest));
        }
    }

    pub fn open_no_follow(path: &Path) -> io::Result<Opened> {
        // Read only. Others may read and write, but not delete or rename the item while it is
        // open, so its checked path stays its path until the handle is closed.
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        describe(file)
    }

    /// What an open handle really is (H2: the write tools describe their own handles too).
    pub fn describe(file: File) -> io::Result<Opened> {
        let i = info(&file)?;
        let a = i.attributes;
        Ok(Opened {
            final_path: final_path(&file)?,
            link: super::attrs_link(a),
            dir: a & super::FILE_ATTRIBUTE_DIRECTORY != 0,
            hidden_or_system: super::attrs_hidden_or_system(a),
            offline: super::attrs_offline(a),
            links: u64::from(i.number_of_links),
            size: (u64::from(i.file_size_high) << 32) | u64::from(i.file_size_low),
            file,
        })
    }

    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
    }

    /// The folder's entries from its handle (`FILE_FULL_DIR_INFO` records, read by offset).
    pub fn list_dir(dir: &File, most: usize) -> io::Result<Vec<DirEntryInfo>> {
        // u64 storage keeps the buffer 8-byte aligned, as the call requires.
        let mut store = vec![0u64; 8 * 1024];
        let bytes_len = store.len() * 8;
        let size = u32::try_from(bytes_len).map_err(io::Error::other)?;
        let mut out = Vec::new();
        let mut class = FILE_FULL_DIRECTORY_RESTART_INFO;
        loop {
            // SAFETY: `store` is a writable, 8-byte aligned buffer of `size` bytes that outlives
            // the call; `dir` is an open folder handle with read (list) access.
            let ok = unsafe {
                GetFileInformationByHandleEx(
                    dir.as_raw_handle(),
                    class,
                    store.as_mut_ptr().cast(),
                    size,
                )
            };
            if ok == 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() == Some(ERROR_NO_MORE_FILES) {
                    return Ok(out);
                }
                return Err(e);
            }
            class = FILE_FULL_DIRECTORY_INFO;
            // SAFETY: the same initialised buffer viewed as bytes; u8 has no alignment or
            // validity requirements, and no mutable borrow of `store` is alive.
            let b: &[u8] =
                unsafe { std::slice::from_raw_parts(store.as_ptr().cast::<u8>(), bytes_len) };
            let mut at = 0usize;
            loop {
                // next u32 (0), index u32 (4), four times i64 (8..40), size i64 (40),
                // allocation i64 (48), attributes u32 (56), name bytes u32 (60), EA u32 (64),
                // name (68).
                if at + 68 > b.len() {
                    return Err(io::Error::other("a folder listing record is cut short"));
                }
                let next = u32_at(b, at) as usize;
                let size = u64::from(u32_at(b, at + 40)) | (u64::from(u32_at(b, at + 44)) << 32);
                let a = u32_at(b, at + 56);
                let name_len = u32_at(b, at + 60) as usize;
                let start = at + 68;
                if start + name_len > b.len() || !name_len.is_multiple_of(2) {
                    return Err(io::Error::other("a folder listing record is cut short"));
                }
                let units: Vec<u16> = b[start..start + name_len]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                let name = String::from_utf16_lossy(&units);
                if name != "." && name != ".." {
                    out.push(DirEntryInfo {
                        name,
                        link: super::attrs_link(a),
                        dir: a & super::FILE_ATTRIBUTE_DIRECTORY != 0,
                        hidden_or_system: super::attrs_hidden_or_system(a),
                        offline: super::attrs_offline(a),
                        size,
                    });
                }
                if next == 0 {
                    break;
                }
                at += next;
            }
            if out.len() >= most {
                return Ok(out);
            }
        }
    }
}

/// Whether `path` is on a drive letter mapped to a network share (`GetDriveTypeW` reports
/// `DRIVE_REMOTE`), such as `Z:\` mapped to `\\server\share`. Review 07 G4: typed folders must
/// not reach the network. Asking for the drive type reads the local drive table only; it does
/// not connect to the share. Paths without a drive letter answer false (the caller refuses
/// those by their text).
pub fn is_network_drive(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        const DRIVE_REMOTE: u32 = 4;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDriveTypeW(root: *const u16) -> u32;
        }
        let text = path.as_os_str().encode_wide().take(2).collect::<Vec<u16>>();
        let [letter, colon] = text[..] else {
            return false;
        };
        let is_letter = char::from_u32(u32::from(letter)).is_some_and(|c| c.is_ascii_alphabetic());
        if !is_letter || colon != u16::from(b':') {
            return false;
        }
        let root = [letter, colon, u16::from(b'\\'), 0];
        // SAFETY: `root` is a NUL-terminated UTF-16 string that outlives the call.
        unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
    }
    #[cfg(target_os = "linux")]
    {
        linux::is_network_folder(path)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = path;
        false
    }
}

/// Bytes free for this user on the volume holding `path` (which must exist), or `None` when
/// Windows can't say. S3 checks this before a backup, a restore or an import writes anything.
pub fn free_space(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        windows_space::free_bytes(path)
    }
    #[cfg(target_os = "linux")]
    {
        linux::free_bytes(path)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = path;
        None
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{DirEntryInfo, Opened};
    use std::ffi::{CString, OsStr};
    use std::fs::{File, Metadata, OpenOptions};
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
    use std::os::unix::io::AsRawFd;
    use std::path::{Path, PathBuf};

    #[cfg(test)]
    thread_local! {
        /// Test hook: runs once in [`list_dir`] after the names are read and before each entry
        /// is looked at, so a test can remove an entry in exactly that window.
        pub static AFTER_NAMES: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Linux hides names that start with a dot.
    fn is_hidden_name(name: &OsStr) -> bool {
        name.as_bytes().first() == Some(&b'.')
    }

    /// A FIFO, socket or device file: never read (reading could block or never end).
    pub fn is_special(meta: &Metadata) -> bool {
        let t = meta.file_type();
        t.is_fifo() || t.is_socket() || t.is_block_device() || t.is_char_device()
    }

    /// `/proc/self/fd/<n>` for an open file: the kernel's own name for what is open.
    fn fd_path(file: &File) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
    }

    pub fn open_no_follow(path: &Path) -> io::Result<Opened> {
        // Read only; O_NONBLOCK so opening a FIFO never waits for a writer (regular files and
        // folders ignore it); O_NOCTTY so a terminal never becomes ours.
        let opened = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC)
            .open(path);
        let file = match opened {
            Ok(file) => file,
            // ELOOP: the last part is a symlink. Open the link itself (O_PATH: it can't be
            // read through) so the caller sees `link` and refuses it, as on Windows.
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(path)?,
            Err(e) => return Err(e),
        };
        describe(file)
    }

    /// What an open file really is (H2: the write tools describe their own handles too).
    pub fn describe(file: File) -> io::Result<Opened> {
        let meta = file.metadata()?; // fstat on the open file
        let final_path = std::fs::read_link(fd_path(&file))?;
        if !final_path.is_absolute() {
            return Err(io::Error::other("an unexpected kind of path"));
        }
        let hidden = final_path.file_name().is_some_and(is_hidden_name);
        Ok(Opened {
            link: meta.file_type().is_symlink(),
            dir: meta.is_dir(),
            hidden_or_system: hidden || is_special(&meta),
            offline: false,
            links: meta.nlink(),
            size: meta.len(),
            final_path,
            file,
        })
    }

    /// The opened folder's entries, read through `/proc/self/fd/<n>` (the folder that is open,
    /// whatever its name is now); each entry is looked at without following it. An entry that
    /// is gone (or can't be looked at) by the time it is looked at is left out, as on Windows,
    /// where the listing itself carries each entry's details.
    pub fn list_dir(dir: &File, most: usize) -> io::Result<Vec<DirEntryInfo>> {
        let base = fd_path(dir);
        let mut names = Vec::new();
        for entry in std::fs::read_dir(&base)?.take(most) {
            names.push(entry?.file_name());
        }
        #[cfg(test)]
        if let Some(f) = AFTER_NAMES.with(|h| h.borrow_mut().take()) {
            f();
        }
        let mut out = Vec::new();
        for name in names {
            let Ok(meta) = std::fs::symlink_metadata(base.join(&name)) else {
                continue;
            };
            out.push(DirEntryInfo {
                name: name.to_string_lossy().into_owned(),
                link: meta.file_type().is_symlink(),
                dir: meta.is_dir(),
                hidden_or_system: is_hidden_name(&name) || is_special(&meta),
                offline: false,
                size: meta.len(),
            });
        }
        Ok(out)
    }

    /// File systems that reach another computer.
    const NETWORK_TYPES: &[&str] = &[
        "nfs",
        "nfs4",
        "cifs",
        "smb3",
        "smbfs",
        "ncpfs",
        "afs",
        "9p",
        "ceph",
        "glusterfs",
        "lustre",
        "davfs",
        "fuse.sshfs",
        "fuse.rclone",
        "fuse.s3fs",
        "fuse.davfs2",
        "fuse.gvfsd-fuse",
        "fuse.gvfs-fuse-daemon",
        "fuse.glusterfs",
        "fuse.cephfs",
    ];

    /// A mount point as `/proc/self/mountinfo` writes it (spaces and the like as `\040`).
    fn unescape(field: &str) -> Vec<u8> {
        let b = field.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'\\'
                && i + 3 < b.len()
                && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c))
            {
                out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0'));
                i += 4;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        out
    }

    /// The file-system type of the mount holding `path`, from `mountinfo`'s text: the longest
    /// mount point that is `path` or one of its parents (by name; nothing is resolved).
    pub fn fs_type_from(mountinfo: &str, path: &Path) -> Option<String> {
        let target = path.as_os_str().as_bytes();
        let mut best: Option<(usize, String)> = None;
        for line in mountinfo.lines() {
            let Some((left, right)) = line.split_once(" - ") else {
                continue;
            };
            let (Some(mount), Some(fs)) = (left.split(' ').nth(4), right.split(' ').next()) else {
                continue;
            };
            let (mount, fs) = (unescape(mount), fs.to_owned());
            let inside = target == mount.as_slice()
                || mount == b"/"
                || (target.starts_with(&mount) && target.get(mount.len()) == Some(&b'/'));
            if inside && best.as_ref().is_none_or(|(n, _)| mount.len() >= *n) {
                best = Some((mount.len(), fs));
            }
        }
        best.map(|(_, fs)| fs)
    }

    /// Whether `fs` is a network file system.
    pub fn is_network_type(fs: &str) -> bool {
        NETWORK_TYPES.contains(&fs)
    }

    /// Whether `path` (absolute) is on a network file system. Only the mount table is read:
    /// the folder itself is never touched, so a slow share can't hold anything up.
    pub fn is_network_folder(path: &Path) -> bool {
        if !path.is_absolute() {
            return false;
        }
        let Ok(text) = std::fs::read_to_string("/proc/self/mountinfo") else {
            return false;
        };
        fs_type_from(&text, path).is_some_and(|fs| is_network_type(&fs))
    }

    /// Bytes this user may still write on the file system holding `path` (`statvfs`).
    pub fn free_bytes(path: &Path) -> Option<u64> {
        let c = CString::new(OsStr::as_bytes(path.as_os_str())).ok()?;
        // SAFETY: an all-zero statvfs is valid; the call writes into it.
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: `c` is a NUL-terminated path alive for the call; `st` is valid for writing.
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
            return None;
        }
        // Both fields are type aliases of u64 on x86_64 Linux.
        Some((st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
    }
}

#[cfg(windows)]
mod windows_space {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            dir: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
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
}

/// S9: the Linux listing leaves out an entry that is gone by the time it is looked at.
#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    use crate::test_support::TempDir;

    fn names(opened: &super::Opened) -> Vec<String> {
        let mut names: Vec<String> = super::list_dir(opened)
            .expect("the listing works")
            .into_iter()
            .map(|e| e.name)
            .collect();
        names.sort();
        names
    }

    #[test]
    fn an_entry_removed_during_a_listing_is_left_out() {
        let dir = TempDir::new();
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("stays.txt"), "a").unwrap();
        std::fs::write(dir.0.join("goes.txt"), "b").unwrap();
        let opened = super::open_no_follow(&dir.0).unwrap();
        assert_eq!(names(&opened), ["goes.txt", "stays.txt"]);
        let gone = dir.0.join("goes.txt");
        super::linux::AFTER_NAMES.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || std::fs::remove_file(&gone).unwrap()));
        });
        assert_eq!(names(&opened), ["stays.txt"]);
    }
}
