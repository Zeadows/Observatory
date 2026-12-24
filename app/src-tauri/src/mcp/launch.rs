//! The checks before a plug-in starts, and the start (D20 section 2).
//!
//! Each file named in the entry (the program, and an interpreter's script) must be a plain file
//! on a drive of this PC, reached without any link or junction. It is opened once so that
//! nobody can write, rename or delete it while the handle is open, judged and hashed through
//! that handle. The handles are held until the plug-in has answered its first requests, because
//! an interpreter only reads its script after it has started. So on Windows the bytes that were
//! checked are the bytes that run, with no gap to swap a file in.
//!
//! **Linux has that gap.** An open file is not locked there: a program running as you could
//! change or replace the file between the check and the start. The hash still notices a file
//! that changed before the check.
//!
//! **What this does not say:** the files a program loads afterwards (its libraries, a script's
//! imports, what a package runner downloads) are not checked, and a running plug-in can do
//! anything you can do.
//!
//! The start never uses a shell: `std::process::Command` with the full path and the arguments
//! apart, an emptied environment, a folder of its own, no window, and on Windows the process is
//! in its job before it runs its first instruction.

use super::config::{Pinned, Server};
use crate::dev::policy;
use crate::win_fs;
use observatory_core::child::{OwnedTree, spawn_tree_suspended};
use observatory_core::signature;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The longest path as the confirmation writes it.
const MAX_SHOWN_PATH: usize = 300;

/// What a path may look like, judged from its text alone.
pub fn check_path_text(path: &str, what: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err(format!("Choose the {what} first."));
    }
    if path.chars().count() > super::config::MAX_PATH {
        return Err(format!(
            "The path of the {what} is over {} characters. Move it somewhere shorter, so the confirmation can show all of it.",
            super::config::MAX_PATH
        ));
    }
    if crate::permissions::confirm::shown_chars(path) > MAX_SHOWN_PATH {
        return Err(format!(
            "The path of the {what} is too long for the confirmation window, which writes an accented letter or a symbol with up to nine characters. Move it to a shorter or simpler folder."
        ));
    }
    if super::config::clean_text(path) != path {
        return Err(format!(
            "The path of the {what} has characters that can’t be shown."
        ));
    }
    if policy::is_unc_like(path) {
        return Err(format!(
            "The {what} is on a network share. Choose one on a drive of this PC."
        ));
    }
    let bytes = path.as_bytes();
    let absolute = if cfg!(windows) {
        bytes.len() > 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/')
            && !path[2..].contains(':')
    } else {
        path.starts_with('/')
    };
    if !absolute || path.split(['\\', '/']).any(|p| p == ".." || p == ".") {
        return Err(format!("The {what} needs its full path on this PC."));
    }
    Ok(())
}

/// A file that passed the checks, held so it can't change until this is dropped (on Windows;
/// see the module docs for Linux).
pub struct Checked {
    pub path: PathBuf,
    pub sha256: String,
    file: File,
}

impl Checked {
    /// Who signed it, in a few words for the confirmation ("signed by X", "has no signature").
    pub fn signer(&self) -> String {
        match signature::verify_file(&self.path, &self.file) {
            Ok(signer) => format!(
                "signed by {}",
                super::config::clean_text(signer.name())
                    .chars()
                    .take(80)
                    .collect::<String>()
            ),
            Err(e) => e.phrase(),
        }
    }
}

const SHELL: &str = "By its name, that program is a command shell or runs whatever it is given. Choose the plug-in’s own program. (Only a reminder: a renamed shell isn’t noticed.)";
const NOT_ELF: &str = "That file isn’t a Linux program (ELF). For a script, choose its interpreter as the program and the file as its script, so both are checked.";
const SCRIPT: &str = "That file is a script that names its interpreter in its first line. Choose the interpreter as the program and this file as its script, so both are checked.";

/// Shells and hosts that would run whatever text or file they are given, by file name. It keeps
/// me from choosing one by mistake; a renamed copy passes.
fn is_shell(path: &Path) -> bool {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    [
        "cmd",
        "powershell",
        "pwsh",
        "wscript",
        "cscript",
        "mshta",
        "rundll32",
        "regsvr32",
        "bash",
        "sh",
        "zsh",
        "dash",
        "wsl",
    ]
    .contains(&stem.as_str())
}

/// Opens and checks one file (see the module docs). `program` files must be something Windows
/// can start by itself: an `.exe`, never a `.cmd` or `.bat`, which would need a shell.
pub fn check_file(path: &str, what: &str, program: bool) -> Result<Checked, String> {
    check_path_text(path, what)?;
    let path = Path::new(path);
    if win_fs::is_network_drive(path) {
        return Err(format!(
            "The {what} is on a network drive. Choose one on a drive of this PC."
        ));
    }
    if program && cfg!(windows) {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if ext != "exe" {
            return Err(if matches!(ext.as_str(), "cmd" | "bat" | "ps1") {
                "A plug-in is started directly, never through a shell, so a .cmd, .bat or .ps1 file can’t be its program. Choose the .exe it runs, for example node.exe with npx-cli.js as its script."
            } else {
                "The program must be an .exe file. For a script, choose its interpreter (such as python.exe or node.exe) as the program and the script below it."
            }
            .to_owned());
        }
    }
    if program && is_shell(path) {
        return Err(SHELL.to_owned());
    }
    let missing = |e: std::io::Error| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("The {what} isn’t there any more: {}", path.display())
        } else {
            format!("The {what} could not be opened ({e}): {}", path.display())
        }
    };
    // A link in the last part, a cloud placeholder, or a folder on the way that is a link.
    let first = match policy::open_exact(path) {
        Ok(opened) => opened,
        Err(policy::OpenFail::Refused(_)) => {
            return Err(format!(
                "The {what} is a link, or is reached through one: {}. Choose the real file.",
                path.display()
            ));
        }
        Err(policy::OpenFail::Io(e)) => return Err(missing(e)),
    };
    if first.dir {
        return Err(format!("The {what} is a folder: {}", path.display()));
    }
    drop(first);
    #[cfg(test)]
    crate::test_support::pauses::hit("plugin-checked", path.parent().unwrap_or(path));
    // The handle everything is judged by. It follows links, so its own final path is compared:
    // a folder swapped for a junction since the look above gives a different one.
    let file = signature::open_locked(path).map_err(missing)?;
    let opened = win_fs::describe(file.try_clone().map_err(missing)?).map_err(missing)?;
    if opened.dir || policy::key(&opened.final_path) != policy::key(path) {
        return Err(format!(
            "The {what} is reached through a link: {}. Choose the real file.",
            path.display()
        ));
    }
    if program {
        let start = first_bytes(&file).map_err(missing)?;
        if let Some(why) = not_a_program(&start, cfg!(target_os = "linux")) {
            return Err(why.to_owned());
        }
    }
    let sha256 = hash(&file).map_err(missing)?;
    Ok(Checked {
        path: path.to_path_buf(),
        sha256,
        file,
    })
}

/// Why a file that starts like this can't be the program. Linux starts the interpreter a `#!`
/// script names, and can hand any other executable text file to `/bin/sh`: nobody checked those,
/// so there it must be an ELF program.
pub(super) fn not_a_program(start: &[u8], linux: bool) -> Option<&'static str> {
    if start.starts_with(b"#!") {
        Some(SCRIPT)
    } else if linux && !start.starts_with(b"\x7fELF") {
        Some(NOT_ELF)
    } else {
        None
    }
}

fn first_bytes(file: &File) -> std::io::Result<Vec<u8>> {
    let mut file = file;
    file.rewind()?;
    let mut start = Vec::new();
    file.take(4).read_to_end(&mut start)?;
    Ok(start)
}

fn hash(file: &File) -> std::io::Result<String> {
    let mut file = file;
    file.rewind()?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Every file of an entry, checked and held.
pub struct Files {
    pub program: Checked,
    pub script: Option<Checked>,
}

pub fn check_files(server: &Server) -> Result<Files, String> {
    Ok(Files {
        program: check_file(&server.program.path, "program", true)?,
        script: server
            .script
            .as_ref()
            .map(|s| check_file(&s.path, "script", false))
            .transpose()?,
    })
}

/// Why a plug-in was not started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    /// A file is not the one that was confirmed. The plug-in has to be switched off and
    /// confirmed again.
    Changed(Pinned),
    Failed(String),
    Stopped,
}

impl StartError {
    pub fn text(&self) -> String {
        match self {
            Self::Changed(p) => format!(
                "{} changed since you confirmed it, so it was not started. It is switched off until you confirm it again.",
                super::config::file_name(&p.path)
            ),
            Self::Failed(why) => why.clone(),
            Self::Stopped => "Stopped before it had started.".to_owned(),
        }
    }
}

fn changed(checked: &Checked, pinned: &Pinned) -> Result<(), StartError> {
    if checked.sha256.eq_ignore_ascii_case(&pinned.sha256) {
        Ok(())
    } else {
        Err(StartError::Changed(Pinned {
            path: pinned.path.clone(),
            sha256: checked.sha256.clone(),
        }))
    }
}

/// The environment a plug-in gets: Windows' own folders, a TEMP of its own, and the entries you
/// listed. Nothing else of Observatory's (no user profile, proxies, tokens or PATH entries).
fn environment(server: &Server, temp: &Path) -> Vec<(String, std::ffi::OsString)> {
    let mut env: Vec<(String, std::ffi::OsString)> = Vec::new();
    if cfg!(windows) {
        let windows = observatory_core::sysdirs::windows_directory();
        let system = observatory_core::sysdirs::system_directory();
        if let Some(windows) = &windows {
            env.push(("SystemRoot".into(), windows.into()));
            env.push(("windir".into(), windows.into()));
        }
        let path: Vec<PathBuf> = system.into_iter().chain(windows).collect();
        if let Ok(path) = std::env::join_paths(path) {
            env.push(("PATH".into(), path));
        }
        env.push(("TEMP".into(), temp.into()));
        env.push(("TMP".into(), temp.into()));
    } else {
        env.push(("PATH".into(), "/usr/bin:/bin".into()));
        env.push(("TMPDIR".into(), temp.into()));
    }
    for (k, v) in &server.env {
        env.retain(|(have, _)| !have.eq_ignore_ascii_case(k));
        env.push((k.clone(), v.into()));
    }
    env
}

/// The plug-in's own folder (`<data>/plugins/<id>`), its working folder, with an empty `temp`.
fn own_folder(root: &Path, id: &str) -> Result<(PathBuf, PathBuf), String> {
    crate::dev::checkpoints::check_store_dir(root, "plug-ins")?;
    let folder = root.join(id);
    let temp = folder.join("temp");
    let make = || -> std::io::Result<()> {
        std::fs::create_dir_all(&folder)?;
        // A link put here meanwhile is not followed: the start is refused instead.
        for dir in [&folder, &temp] {
            if std::fs::symlink_metadata(dir).is_ok_and(|m| win_fs::is_link(&m)) {
                return Err(std::io::Error::other("it is a link"));
            }
        }
        if temp.exists() {
            // Files another program still holds stay; the plug-in starts all the same.
            let _ = std::fs::remove_dir_all(&temp);
        }
        std::fs::create_dir_all(&temp)
    };
    make().map_err(|e| {
        format!(
            "The plug-in’s own folder can’t be used ({e}): {}",
            folder.display()
        )
    })?;
    Ok((folder, temp))
}

/// Checks the files against the hashes you confirmed and starts the program. `root` is the
/// plug-ins folder. This is the only place a plug-in is started (a test reads the source).
/// Keep the returned [`Files`] until the plug-in has read them (after its first answers).
pub fn start(server: &Server, root: &Path) -> Result<(OwnedTree, Files), StartError> {
    let files = check_files(server).map_err(StartError::Failed)?;
    changed(&files.program, &server.program)?;
    if let (Some(checked), Some(pinned)) = (&files.script, &server.script) {
        changed(checked, pinned)?;
    }
    let (folder, temp) = own_folder(root, &server.id).map_err(StartError::Failed)?;
    let mut command = Command::new(&files.program.path);
    if let Some(script) = &files.script {
        command.arg(&script.path);
    }
    command
        .args(&server.args)
        .env_clear()
        .envs(environment(server, &temp))
        .current_dir(&folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let tree = spawn_tree_suspended(&mut command)
        .map_err(|e| StartError::Failed(format!("It could not be started: {e}")))?;
    Ok((tree, files))
}
