//! Reading and writing what I chose for a box, by the rules the workspace tools use: a full path
//! on this PC, no links, no secrets files, nothing hidden, no system folders, no cloud
//! placeholders. The rules run when something is chosen and again at every use, and reads and
//! writes go through the handle that was checked.
//!
//! A file to write must sit in a folder the workspace could have (`check_folder_to_allow`), so a
//! box can never write to the top of a drive, the home folder itself or a system folder.

use crate::dev::fsops;
use crate::dev::policy::{
    Allowed, OpenFail, Place, check_file_to_read, check_folder_to_allow, check_handle,
    check_path_text, open_allowed, open_exact, resolve_place,
};
use crate::dev::tools::{fmt_size, folder_files, looks_binary, read_capped};
use observatory_chats::decode_text;
use observatory_ollama::CancelToken;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The biggest text file read.
pub const MAX_READ: u64 = 4 * 1024 * 1024;
/// All the files of one folder together.
const MAX_FOLDER: usize = 6 * 1024 * 1024;
/// The biggest file written, or added to.
const MAX_WRITE: u64 = 32 * 1024 * 1024;
const WALK_ENTRIES: usize = 60_000;
const WALK_TIME: Duration = Duration::from_secs(60);
const PDF: &str = "It is a PDF. Put it in a knowledge collection and use Search knowledge.";
const NOT_TEXT: &str = "It is not a text file.";

fn opening(e: OpenFail) -> String {
    match e {
        OpenFail::Refused(r) => r.0,
        OpenFail::Io(e) if e.kind() == std::io::ErrorKind::NotFound => {
            "It is not there any more.".to_owned()
        }
        OpenFail::Io(e) => format!("It could not be opened ({e})."),
    }
}

fn text_of(bytes: &[u8]) -> Result<String, String> {
    if bytes.starts_with(b"%PDF") {
        return Err(PDF.to_owned());
    }
    if looks_binary(bytes) {
        return Err(NOT_TEXT.to_owned());
    }
    decode_text(bytes).ok_or_else(|| NOT_TEXT.to_owned())
}

/// Opens a checked path and reads its text. `root` is what the handle must be inside.
fn read_checked(path: &Path, root: &Path, max: u64) -> Result<String, String> {
    let mut opened = open_exact(path).map_err(opening)?;
    check_handle(&opened, path, root).map_err(|r| r.0)?;
    if opened.dir {
        return Err("It is a folder, not a file.".to_owned());
    }
    if opened.links != 1 {
        return Err("It has a second name elsewhere (a hard link), so it is not read.".to_owned());
    }
    let bytes = read_capped(&mut opened, max)
        .map_err(|e| format!("It could not be read ({e})."))?
        .ok_or_else(|| format!("It is too big (the limit is {}).", fmt_size(max)))?;
    text_of(&bytes)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// One chosen file of at most `max` bytes: its name and text.
pub fn read_file(path: &Path, max: u64) -> Result<(String, String), String> {
    let (path, root) = check_file_to_read(path)?;
    let text = read_checked(&path, &root, max)?;
    Ok((file_name(&path), text))
}

/// The text files of a chosen folder.
#[derive(Debug, Default)]
pub struct Folder {
    /// The path inside the folder (with `/`), and the text.
    pub files: Vec<(String, String)>,
    /// What was left out, and why.
    pub left_out: Vec<(String, String)>,
    /// Why not everything was looked at.
    pub partial: Option<String>,
}

/// The file endings a Folder box takes, in lower case. None: every text file.
pub fn endings(text: &str) -> Vec<String> {
    text.split([' ', ',', ';'])
        .map(|e| e.trim().trim_start_matches('*').to_lowercase())
        .filter(|e| !e.is_empty())
        .collect()
}

pub fn read_folder(
    path: &Path,
    only: &str,
    inside: bool,
    most: usize,
    cancel: &CancelToken,
) -> Result<Folder, String> {
    check_path_text(path)?;
    let root = PathBuf::from(check_folder_to_allow(&path.to_string_lossy())?);
    let walked = folder_files(&root, WALK_ENTRIES, WALK_TIME, cancel);
    let endings = endings(only);
    let label = |p: &Path| {
        p.strip_prefix(&root)
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let mut out = Folder {
        partial: walked.partial.then(|| {
            "The folder is too big to look through completely, so only part of it was used."
                .to_owned()
        }),
        ..Folder::default()
    };
    out.left_out.extend(
        walked
            .skipped
            .iter()
            .map(|(p, why)| (label(p), (*why).to_owned())),
    );
    let mut found: Vec<(String, PathBuf)> = walked
        .files
        .into_iter()
        .map(|p| (label(&p), p))
        .filter(|(name, _)| inside || !name.contains('/'))
        .filter(|(name, _)| {
            let name = name.to_lowercase();
            endings.is_empty() || endings.iter().any(|e| name.ends_with(e))
        })
        .collect();
    found.sort_by_cached_key(|(name, _)| (name.to_lowercase(), name.clone()));
    let mut bytes = 0;
    for (name, path) in found {
        if cancel.is_cancelled() {
            break;
        }
        if out.files.len() == most {
            out.left_out
                .push((name, format!("It is after the first {most} files.")));
            continue;
        }
        match read_checked(&path, &root, MAX_READ) {
            Ok(text) if bytes + text.len() > MAX_FOLDER => out.left_out.push((
                name,
                format!(
                    "There was no room for it: one run reads at most {} from a folder.",
                    fmt_size(MAX_FOLDER as u64)
                ),
            )),
            Ok(text) => {
                bytes += text.len();
                out.files.push((name, text));
            }
            Err(why) => out.left_out.push((name, why)),
        }
    }
    Ok(out)
}

/// What to do when the file is already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Replace,
    Add,
    Number,
}

impl How {
    pub fn parse(name: &str) -> Self {
        match name {
            "add" => Self::Add,
            "number" => Self::Number,
            _ => Self::Replace,
        }
    }
}

/// Whether a file may be written here, and where that is: the folder that holds it, and its name.
/// Nothing is changed.
pub fn check_target(path: &Path) -> Result<(String, String), String> {
    let path = check_path_text(path)?;
    let name = file_name(&path);
    let parent = path
        .parent()
        .filter(|_| !name.is_empty())
        .ok_or("Choose a file, not a folder.")?;
    let folder = check_folder_to_allow(&parent.to_string_lossy())?;
    match resolve_place(std::slice::from_ref(&folder), &name).map_err(|r| r.0)? {
        Place::Existing(_) => {}
        Place::New(p) if p.missing.len() == 1 => {}
        Place::New(_) => return Err("Its folder is not there any more.".to_owned()),
    }
    Ok((folder, name))
}

/// Writes `text` to the chosen file. Returns the name it was written under.
pub fn write(path: &Path, text: &str, how: How) -> Result<String, String> {
    if text.len() as u64 > MAX_WRITE {
        return Err(format!(
            "The text is too long to write (the limit is {}).",
            fmt_size(MAX_WRITE)
        ));
    }
    let (folder, name) = check_target(path)?;
    match how {
        How::Number => {
            let (stem, ending) = match name.rfind('.') {
                Some(i) if i > 0 => name.split_at(i),
                _ => (name.as_str(), ""),
            };
            // The first free number: `report.md`, `report 2.md`, `report 3.md`.
            for n in 1..=9_999 {
                let name = if n == 1 {
                    name.clone()
                } else {
                    format!("{stem} {n}{ending}")
                };
                if let Place::New(_) = place(&folder, &name)? {
                    write_one(&folder, &name, text, false)?;
                    return Ok(name);
                }
            }
            Err("There are too many numbered copies already.".to_owned())
        }
        How::Replace | How::Add => {
            write_one(&folder, &name, text, how == How::Add)?;
            Ok(name)
        }
    }
}

fn place(folder: &str, name: &str) -> Result<Place, String> {
    resolve_place(&[folder.to_owned()], name).map_err(|r| r.0)
}

fn write_one(folder: &str, name: &str, text: &str, add: bool) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("“{name}” could not be written ({e}).");
    match place(folder, name)? {
        Place::Existing(at) => {
            let mut opened = fsops::open_for_write(&at.abs).map_err(failed)?;
            check_handle(&opened, &at.abs, &at.root).map_err(|r| r.0)?;
            if opened.dir {
                return Err(format!("“{name}” is a folder now."));
            }
            if opened.links != 1 {
                return Err(format!(
                    "“{name}” is a hard link (it may be a file somewhere else), so it is never changed."
                ));
            }
            if add {
                append(&mut opened, text).map_err(failed)
            } else {
                fsops::rewrite(&mut opened, text.as_bytes()).map_err(failed)
            }
        }
        Place::New(at) => {
            // The folder is held open and checked, so it can't be swapped for a link meanwhile.
            let parent = open_allowed(&Allowed {
                abs: at.base.clone(),
                root: at.root.clone(),
            })
            .map_err(opening)?;
            if !parent.dir {
                return Err("Its folder is not there any more.".to_owned());
            }
            let mut opened = fsops::create_file_at(&parent, &at.base, name).map_err(failed)?;
            if let Err(r) = check_handle(&opened, &at.abs, &at.root) {
                drop(opened);
                let _ = fsops::remove_at(&parent, &at.base, name, false);
                return Err(r.0);
            }
            fsops::rewrite(&mut opened, text.as_bytes()).map_err(failed)
        }
    }
}

/// Adds to the end of an open file, on a new line. What was there is not written again, so a
/// write that is cut off can't lose it.
fn append(opened: &mut crate::win_fs::Opened, text: &str) -> std::io::Result<()> {
    let refused = |why: &str| Err(std::io::Error::other(why.to_owned()));
    if opened.size + text.len() as u64 > MAX_WRITE {
        return refused("it is too big to add to");
    }
    let mut start = [0; 2];
    let read = opened.file.read(&mut start)?;
    if read == 2 && (start == [0xff, 0xfe] || start == [0xfe, 0xff]) {
        return refused("it is a UTF-16 text file, and only UTF-8 can be added to");
    }
    let mut last = *b"\n";
    if read > 0 {
        opened.file.seek(SeekFrom::End(-1))?;
        opened.file.read_exact(&mut last)?;
    }
    opened.file.seek(SeekFrom::End(0))?;
    if last != *b"\n" {
        opened.file.write_all(b"\n")?;
    }
    opened.file.write_all(text.as_bytes())?;
    opened.file.flush()?;
    opened.file.sync_all()
}
