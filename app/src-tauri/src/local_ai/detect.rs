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
//!
//! S9, Linux: the program is `ollama`, looked for where Ollama's install script and the
//! distribution packages put it (`/usr/local/bin/ollama`, then `/usr/bin/ollama`), then on
//! `PATH` (absolute entries only). Ollama usually runs there as the `ollama` systemd service,
//! whose models live in the service user's home (`/usr/share/ollama/.ollama/models`) unless its
//! unit sets `OLLAMA_MODELS`; the unit file and its drop-ins are read once at start-up (never an
//! `EnvironmentFile`, which may hold secrets), and when they can't say, the folder is unknown.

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
    /// S9, Linux: Ollama's install places, tried in order before `PATH` ([`LINUX_INSTALL_PATHS`]
    /// on a real machine; empty on Windows, in the self-tests and in most tests).
    pub install_paths: Vec<PathBuf>,
    /// S9, Linux: the `ollama` systemd service's models folder, when the service is installed.
    pub service: Option<ServiceModels>,
}

/// Where Ollama's install script and the distribution packages put the program on Linux.
pub const LINUX_INSTALL_PATHS: [&str; 2] = ["/usr/local/bin/ollama", "/usr/bin/ollama"];

/// The `ollama` service's unit file: Ollama's install script writes the first, packages the
/// others. Its drop-in folder is `<unit>.d`.
pub const LINUX_SERVICE_UNITS: [&str; 3] = [
    "/etc/systemd/system/ollama.service",
    "/usr/lib/systemd/system/ollama.service",
    "/lib/systemd/system/ollama.service",
];

/// Where `systemctl edit ollama` puts the service's overrides (`*.conf`, read in name order).
pub const LINUX_SERVICE_DROP_INS: &str = "/etc/systemd/system/ollama.service.d";

/// The models folder of the service user `ollama` that Ollama's install script creates (its
/// home is `/usr/share/ollama`).
pub const LINUX_SERVICE_MODELS: &str = "/usr/share/ollama/.ollama/models";

/// What the `ollama` systemd service's unit says about its models folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceModels {
    /// Nothing set: the service user's default ([`LINUX_SERVICE_MODELS`]).
    Default,
    /// `Environment=OLLAMA_MODELS=<path>` (an absolute path).
    Set(PathBuf),
    /// It can't be told from the unit (another service user, an `EnvironmentFile`, a value
    /// that isn't an absolute path).
    Unknown,
}

impl Env {
    /// The real machine: the known folders from Tauri plus the two variables named above (and,
    /// on Linux, the install places and the service's unit).
    pub fn from_process(local_app_data: Option<PathBuf>, home: Option<PathBuf>) -> Self {
        Self {
            local_app_data,
            home,
            path: std::env::var_os("PATH"),
            ollama_models: std::env::var_os("OLLAMA_MODELS"),
            install_paths: if cfg!(windows) {
                Vec::new()
            } else {
                LINUX_INSTALL_PATHS.iter().map(PathBuf::from).collect()
            },
            service: if cfg!(windows) {
                None
            } else {
                read_service_unit()
            },
        }
    }
}

/// Reads the `ollama` service's unit and drop-ins (Linux), if the service is installed.
fn read_service_unit() -> Option<ServiceModels> {
    let unit = LINUX_SERVICE_UNITS
        .iter()
        .map(Path::new)
        .find(|p| p.is_file())?;
    let mut texts = vec![std::fs::read_to_string(unit).unwrap_or_default()];
    if let Ok(entries) = std::fs::read_dir(LINUX_SERVICE_DROP_INS) {
        let mut confs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "conf"))
            .collect();
        confs.sort();
        texts.extend(confs.iter().filter_map(|p| std::fs::read_to_string(p).ok()));
    }
    Some(service_models(&texts))
}

/// What a unit file and its drop-ins (in systemd's order) say about the models folder. The last
/// `OLLAMA_MODELS` wins, as in systemd. Only `User=` and `Environment=` lines are read.
pub fn service_models(texts: &[String]) -> ServiceModels {
    let mut user: Option<String> = None;
    let mut models: Option<String> = None;
    let mut env_file = false;
    for line in texts.iter().flat_map(|t| t.lines()) {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("User=") {
            user = Some(v.trim().to_owned());
        } else if line.starts_with("EnvironmentFile=") {
            env_file = true;
        } else if let Some(v) = line.strip_prefix("Environment=") {
            for word in env_words(v) {
                if let Some(path) = word.strip_prefix("OLLAMA_MODELS=") {
                    models = Some(path.to_owned());
                }
            }
        }
    }
    match models {
        Some(p) if Path::new(&p).is_absolute() => ServiceModels::Set(PathBuf::from(p)),
        Some(_) => ServiceModels::Unknown,
        None if env_file => ServiceModels::Unknown,
        None if user.as_deref().is_none_or(|u| u == "ollama") => ServiceModels::Default,
        None => ServiceModels::Unknown,
    }
}

/// The assignments on one `Environment=` line: space-separated, each optionally in double
/// quotes (`Environment="A=1" "B=two words"`).
fn env_words(v: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in v.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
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

/// The program's file name: `ollama.exe` on Windows, `ollama` on Linux.
#[cfg(windows)]
pub const EXE: &str = "ollama.exe";
#[cfg(not(windows))]
pub const EXE: &str = "ollama";

/// The installer's folder for `ollama.exe` (Windows only; S9: Linux uses
/// [`Env::install_paths`]).
pub fn install_folder_exe(env: &Env) -> Option<PathBuf> {
    env.local_app_data
        .as_ref()
        .filter(|_| cfg!(windows))
        .map(|d| d.join("Programs").join("Ollama").join(EXE))
}

/// Whether a resolved file name is Ollama's program (Windows ignores case; Linux doesn't).
fn is_exe_name(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    if cfg!(windows) {
        name.eq_ignore_ascii_case(EXE)
    } else {
        name == EXE
    }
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
    let name_ok = resolved.file_name().is_some_and(is_exe_name);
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
    // Linux: Ollama's own install places (empty on Windows).
    if let Some(exe) = env.install_paths.iter().find_map(|p| verify_exe(p)) {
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
#[cfg(test)]
pub fn models_folder(env: &Env) -> Option<ModelsFolder> {
    models_folder_for(env, false)
}

/// [`models_folder`], knowing whether the Ollama that is (or would be) downloading is the one
/// Observatory started (`ours`). S9, Linux: when the `ollama` service is installed and Ollama
/// isn't Observatory's own, the service's folder (`source` `service` or
/// `service-ollama-models`), or `None` when its unit can't say. Windows: `ours` changes nothing.
pub fn models_folder_for(env: &Env, ours: bool) -> Option<ModelsFolder> {
    match (&env.service, ours) {
        (Some(ServiceModels::Default), false) => {
            return Some(ModelsFolder {
                path: PathBuf::from(LINUX_SERVICE_MODELS),
                source: "service",
            });
        }
        (Some(ServiceModels::Set(p)), false) => {
            return Some(ModelsFolder {
                path: p.clone(),
                source: "service-ollama-models",
            });
        }
        (Some(ServiceModels::Unknown), false) => return None,
        _ => {}
    }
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
    let lm_studio = (cfg!(windows)
        && env.local_app_data.as_ref().is_some_and(|d| {
            let programs = d.join("Programs");
            ["LM Studio", "lm-studio"]
                .iter()
                .any(|folder| programs.join(folder).join("LM Studio.exe").is_file())
        }))
        || env
            .home
            .as_ref()
            .is_some_and(|h| h.join(".lmstudio").is_dir());
    if lm_studio {
        found.push("LM Studio");
    }
    let llama_cpp = env.path.as_ref().is_some_and(|path| {
        std::env::split_paths(path)
            .filter(|dir| dir.is_absolute())
            .any(|dir| {
                dir.join(if cfg!(windows) {
                    "llama-server.exe"
                } else {
                    "llama-server"
                })
                .is_file()
            })
    });
    if llama_cpp {
        found.push("llama.cpp server");
    }
    found
}
