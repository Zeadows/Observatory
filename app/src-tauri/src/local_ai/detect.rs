//! S8a: what the setup's system check and the Local AI control need to know about this PC,
//! read-only: where `ollama.exe` is, which folder holds Ollama's models and how much room its
//! drive has, and whether other local AI apps are installed.
//!
//! Only install paths are looked at: nothing is started, no port is probed and no file is
//! opened beyond asking whether it exists. Two environment variables are read, both because the
//! owner's brief for S8a names them and both only here: `PATH` (to find `ollama.exe` when it
//! was installed elsewhere) and `OLLAMA_MODELS` (Ollama's own setting for its models folder).
//! The other folders come from Windows' known-folder answers (Tauri's path resolver), not from
//! environment variables. Nothing found here is logged except through `applog::path`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Where to look. Built from the running process by [`Env::from_process`], or from temporary
/// folders in the tests.
#[derive(Clone, Debug, Default)]
pub struct Env {
    /// `%LOCALAPPDATA%` (Windows' known folder), where Ollama and LM Studio install per user.
    pub local_app_data: Option<PathBuf>,
    /// The user's home folder, for `.ollama\models` and `.lmstudio`.
    pub home: Option<PathBuf>,
    /// The `PATH` variable as it was when Observatory started.
    pub path: Option<OsString>,
    /// The `OLLAMA_MODELS` variable, if set.
    pub ollama_models: Option<OsString>,
}

impl Env {
    /// The real machine: the known folders from Tauri plus the two variables named above.
    pub fn from_process(local_app_data: Option<PathBuf>, home: Option<PathBuf>) -> Self {
        Self {
            local_app_data,
            home,
            path: std::env::var_os("PATH"),
            ollama_models: std::env::var_os("OLLAMA_MODELS"),
        }
    }
}

/// How `ollama.exe` was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoundBy {
    /// Ollama's own installer's folder, `%LOCALAPPDATA%\Programs\Ollama`.
    InstallFolder,
    /// A folder on `PATH`.
    Path,
}

impl FoundBy {
    pub fn id(self) -> &'static str {
        match self {
            FoundBy::InstallFolder => "install-folder",
            FoundBy::Path => "path",
        }
    }
}

/// A verified `ollama.exe`: an absolute path to an existing file named `ollama.exe` on a
/// local drive, with links resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub exe: PathBuf,
    pub by: FoundBy,
}

const EXE: &str = "ollama.exe";

/// The installer's folder for `ollama.exe`.
pub fn install_folder_exe(env: &Env) -> Option<PathBuf> {
    env.local_app_data
        .as_ref()
        .map(|d| d.join("Programs").join("Ollama").join(EXE))
}

/// `\\?\C:\x` → `C:\x` (what `canonicalize` returns on Windows), keeping `\\?\UNC\…` as it is
/// so the network check below refuses it.
fn plain(p: PathBuf) -> PathBuf {
    let text = p.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => p,
    }
}

/// Checks a candidate: it must be absolute, exist as a file, resolve (through any link) to a
/// file still named `ollama.exe`, and sit on a local drive (not `\\server\share` or a mapped
/// network drive). Returns the resolved path.
// S8b: finding is by location only; the signature is checked right before each start (the
// supervisor's gate, `trust.rs`), on a handle that stops the file being swapped meanwhile.
pub fn verify_exe(candidate: &Path) -> Option<PathBuf> {
    if !candidate.is_absolute() || !candidate.is_file() {
        return None;
    }
    let resolved = plain(std::fs::canonicalize(candidate).ok()?);
    let name_ok = resolved
        .file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(EXE));
    let text = resolved.to_string_lossy();
    let local = !text.starts_with(r"\\") && !crate::win_fs::is_network_drive(&resolved);
    (name_ok && local && resolved.is_file()).then_some(resolved)
}

/// Finds `ollama.exe`: the installer's folder first, then each absolute folder on `PATH` in
/// order (relative entries such as `.` are skipped: they would make the answer depend on the
/// current folder).
pub fn find_ollama(env: &Env) -> Option<Found> {
    if let Some(exe) = install_folder_exe(env).as_deref().and_then(verify_exe) {
        return Some(Found {
            exe,
            by: FoundBy::InstallFolder,
        });
    }
    let path = env.path.as_ref()?;
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| verify_exe(&dir.join(EXE)))
        .map(|exe| Found {
            exe,
            by: FoundBy::Path,
        })
}

/// Where Ollama's models are, and why that folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelsFolder {
    pub path: PathBuf,
    /// `ollama-models` (the `OLLAMA_MODELS` variable) or `default` (`<home>\.ollama\models`).
    pub source: &'static str,
}

impl ModelsFolder {
    /// The drive, as Windows writes it (`C:`), when the path starts with one.
    pub fn drive(&self) -> Option<String> {
        match self.path.components().next()? {
            std::path::Component::Prefix(p) => match p.kind() {
                std::path::Prefix::Disk(d) | std::path::Prefix::VerbatimDisk(d) => {
                    Some(format!("{}:", char::from(d).to_ascii_uppercase()))
                }
                _ => None,
            },
            _ => None,
        }
    }
}

/// The folder Ollama really downloads into: `OLLAMA_MODELS` when it is an absolute path, else
/// Ollama's default. (Settings › Usage's own models folder is not used here: Observatory does
/// not pass it to Ollama, so it says nothing about where a download lands.)
pub fn models_folder(env: &Env) -> Option<ModelsFolder> {
    if let Some(v) = env
        .ollama_models
        .as_ref()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return Some(ModelsFolder {
            path: v,
            source: "ollama-models",
        });
    }
    env.home.as_deref().map(|home| ModelsFolder {
        path: crate::paths::ollama_models_default(home),
        source: "default",
    })
}

/// Bytes free on the drive holding `folder` (which may not exist yet: its nearest existing
/// parent is asked). `None` for a network folder or when Windows can't say.
pub fn free_bytes(folder: &Path) -> Option<u64> {
    if folder.to_string_lossy().starts_with(r"\\") || crate::win_fs::is_network_drive(folder) {
        return None;
    }
    let existing = folder.ancestors().find(|p| p.is_dir())?;
    crate::win_fs::free_space(existing)
}

/// Other local AI apps found by their install paths only (no port is probed): their names.
pub fn other_apps(env: &Env) -> Vec<&'static str> {
    let mut found = Vec::new();
    let lm_studio = env.local_app_data.as_ref().is_some_and(|d| {
        let programs = d.join("Programs");
        ["LM Studio", "lm-studio"]
            .iter()
            .any(|folder| programs.join(folder).join("LM Studio.exe").is_file())
    }) || env
        .home
        .as_ref()
        .is_some_and(|h| h.join(".lmstudio").is_dir());
    if lm_studio {
        found.push("LM Studio");
    }
    let llama_cpp = env.path.as_ref().is_some_and(|path| {
        std::env::split_paths(path)
            .filter(|dir| dir.is_absolute())
            .any(|dir| dir.join("llama-server.exe").is_file())
    });
    if llama_cpp {
        found.push("llama.cpp server");
    }
    found
}
