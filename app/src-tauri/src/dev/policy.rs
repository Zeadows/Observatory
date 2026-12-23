//! Developer mode path rules, ported from LOCAL's `server/devtools/policy.js`: which folders may
//! be allowed, and whether a path the model (or the owner) asks for is inside them. Read-only:
//! nothing here writes, moves or deletes anything. Links (symlinks, junctions, any reparse
//! point) are never followed.
//!
//! LOCAL's rules are kept as they are (the same refusals and the same plain-English wording).
//! Observatory refuses more, because Windows has more ways to name a file than Node's string
//! paths show (each one is marked "Observatory" below):
//! - only `X:\…` paths count as absolute (Node also accepts a drive-relative `\folder`);
//! - device and verbatim paths (`\\?\`, `\\.\`), alternate data streams (`file.txt:stream`),
//!   reserved device names (`CON`, `NUL`, `COM1`…) and names ending in a dot or space;
//! - hidden or system items (Windows attributes) and cloud placeholders, which would be
//!   downloaded when read;
//! - every reparse point, not only the links Node reports.
//!
//! S9, Linux: the same rules with Linux paths. A full path starts with `/`, names compare with
//! their case, `.` and `..` are resolved by their text (a link on the way is refused anyway),
//! the home folder is `$HOME`, the system folders are Linux's (`/etc`, `/usr`, `/var`…) and the
//! hidden folders that hold settings (`~/.config`, `~/.local`, `~/.cache`). A name starting with
//! a dot counts as hidden, as the Windows hidden attribute does. Stream and device names, a
//! trailing dot or space and the network-drive check are Windows-only, because Linux has no such
//! names.

use crate::chat::service::js_len;
use crate::win_fs;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// A path that must not be read, with the reason the model (or the owner) is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(pub String);

impl Refused {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// A separator on Windows (`\` and `/`); on Linux only `/` (a `\` is part of a name there).
fn is_sep(c: char) -> bool {
    if cfg!(windows) {
        c == '\\' || c == '/'
    } else {
        c == '/'
    }
}

/// The separator in a comparison key ([`key`]).
const KEY_SEP: char = if cfg!(windows) { '\\' } else { '/' };

/// `path.resolve(p)` with trailing separators removed (Node's `norm`). Windows resolves `.` and
/// `..` here, exactly as it would when opening the path. S9: elsewhere `std::path::absolute`
/// keeps `..`, so it is resolved by its text here (never above `/`).
pub fn norm(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    #[cfg(not(windows))]
    let abs = {
        let mut out = PathBuf::new();
        for c in abs.components() {
            match c {
                Component::CurDir => {}
                Component::ParentDir => {
                    out.pop();
                }
                other => out.push(other.as_os_str()),
            }
        }
        out
    };
    let mut s = abs.to_string_lossy().into_owned();
    let root_len = root_len(&s);
    while s.len() > root_len && s.ends_with(is_sep) {
        s.pop();
    }
    PathBuf::from(s)
}

/// Length of `C:\` (3) for a drive path, else 0. Linux: 1 for a path starting with `/`.
fn root_len(s: &str) -> usize {
    let b = s.as_bytes();
    if cfg!(not(windows)) {
        return usize::from(b.first() == Some(&b'/'));
    }
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && is_sep(b[2] as char) {
        3
    } else {
        0
    }
}

/// The comparison key: Windows paths compare without case. Linux names keep their case.
pub(crate) fn key(p: &Path) -> String {
    let s = norm(p).to_string_lossy().into_owned();
    if cfg!(windows) {
        s.replace('/', "\\").to_lowercase()
    } else {
        s
    }
}

/// True when `child` is `parent` or inside it.
pub fn is_within(child: &Path, parent: &Path) -> bool {
    let c = key(child);
    let p = key(parent);
    if c == p {
        return true;
    }
    let prefix = if p.ends_with(KEY_SEP) {
        p
    } else {
        format!("{p}{KEY_SEP}")
    };
    c.starts_with(&prefix)
}

/// A folder path as text with its case folded where the system ignores case: lower case on
/// Windows, unchanged on Linux (S9: `/a/Proj` and `/a/proj` are two folders there). For
/// comparing stored folder texts and binding confirmations to them.
pub fn fold_case(s: &str) -> String {
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.to_owned()
    }
}

/// Whether two stored folder texts name the same folder ([`fold_case`] on both).
pub fn same_folder_text(a: &str, b: &str) -> bool {
    fold_case(a) == fold_case(b)
}

/// S9: Linux hides a name that starts with a dot (the Windows hidden attribute is checked
/// from the file instead, so this is always false there).
pub(super) fn is_hidden_name(name: &str) -> bool {
    cfg!(not(windows)) && name.starts_with('.') && name != "." && name != ".."
}

// ---------- secrets ----------

/// Folder names that may hold secrets (compared without case).
const SECRET_DIRS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".gpg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".git",
    ".password-store",
    "appdata",
    "user data",
    "profiles",
    ".mozilla",
    "credentials",
    "secrets",
    ".secrets",
];

/// LOCAL's key and certificate extensions (`\.(pem|key|…)$`).
const SECRET_EXTENSIONS: &[&str] = &[
    "pem",
    "key",
    "p12",
    "pfx",
    "ppk",
    "kdbx",
    "kdb",
    "keystore",
    "jks",
    "gpg",
    "asc",
    "crt",
    "cer",
    "der",
    "keychain",
    "keychain-db",
];

/// LOCAL's `SECRET_FILE_PATTERNS`, written out (no regex crate). `n` is lower case.
fn is_secret_file_name(n: &str) -> bool {
    // /^\.env$/, /^\.env\..*/ and /\.env$/
    if n == ".env" || n.starts_with(".env.") || n.ends_with(".env") {
        return true;
    }
    // /^id_(rsa|dsa|ecdsa|ed25519)(\.pub)?$/
    let key = n.strip_suffix(".pub").unwrap_or(n);
    if ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"].contains(&key) {
        return true;
    }
    // /\.(pem|key|…)$/
    if let Some((_, ext)) = n.rsplit_once('.')
        && SECRET_EXTENSIONS.contains(&ext)
    {
        return true;
    }
    // "keychain-db" has a dash, so `rsplit_once` above misses names like "a.keychain-db".
    if n.ends_with(".keychain-db") {
        return true;
    }
    // /credential/, /secret/, /passw(or)?d/
    if n.contains("credential")
        || n.contains("secret")
        || n.contains("passwd")
        || n.contains("password")
    {
        return true;
    }
    // /^\.(npmrc|pypirc|netrc|git-credentials|pgpass|htpasswd)$/
    if [
        ".npmrc",
        ".pypirc",
        ".netrc",
        ".git-credentials",
        ".pgpass",
        ".htpasswd",
    ]
    .contains(&n)
    {
        return true;
    }
    // /^(_netrc|known_hosts|authorized_keys)$/
    if ["_netrc", "known_hosts", "authorized_keys"].contains(&n) {
        return true;
    }
    // /^(login data|cookies|web data|local state)( journal|-journal)?$/
    let base = n
        .strip_suffix(" journal")
        .or_else(|| n.strip_suffix("-journal"))
        .unwrap_or(n);
    if ["login data", "cookies", "web data", "local state"].contains(&base) {
        return true;
    }
    // /^(key[34]\.db|logins\.json|cookies\.sqlite|signons\.sqlite|cert[89]\.db)$/
    if [
        "key3.db",
        "key4.db",
        "logins.json",
        "cookies.sqlite",
        "signons.sqlite",
        "cert8.db",
        "cert9.db",
    ]
    .contains(&n)
    {
        return true;
    }
    // /^token(s)?(\.json|\.txt)?$/
    let stem = n
        .strip_suffix(".json")
        .or_else(|| n.strip_suffix(".txt"))
        .unwrap_or(n);
    if stem == "token" || stem == "tokens" {
        return true;
    }
    // H5 review: Terraform variable files, cloud service-account keys and WordPress's
    // database settings often hold secrets too.
    if n.ends_with(".tfvars")
        || n.ends_with(".tfvars.json")
        || n == "wp-config.php"
        || (n.ends_with(".json")
            && (n.contains("service-account") || n.contains("service_account")))
    {
        return true;
    }
    // /^\.credentials\.json$/ (also caught by "credential") and /^settings\.local\.json$/
    n == ".credentials.json" || n == "settings.local.json"
}

/// True for a file or folder name that may hold secrets (never listed, read or searched).
pub fn is_secret_name(name: &str, dir: bool) -> bool {
    let n = name.to_lowercase();
    if dir {
        SECRET_DIRS.contains(&n.as_str()) || n == ".env"
    } else {
        is_secret_file_name(&n)
    }
}

/// Folders skipped when searching (never secret, just noise).
pub const NOISE_DIRS: &[&str] = &[
    "node_modules",
    "__pycache__",
    ".venv",
    "venv",
    ".cache",
    ".next",
    "dist",
    "build",
    "obj",
    "bin",
    ".vs",
    ".idea",
];

// ---------- names Windows treats specially (Observatory) ----------

/// `CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9` (with any extension, and with the
/// superscript digits Windows also accepts).
fn is_device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) {
        return true;
    }
    let mut chars = stem.chars();
    let prefix: String = chars.by_ref().take(3).collect();
    let rest: String = chars.collect();
    (prefix == "COM" || prefix == "LPT")
        && rest.chars().count() == 1
        && rest
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
}

/// Why a normalised path is not a plain local path, if it is not: a stream name (`:` after the
/// drive), a device name, or a name ending in a dot or space.
fn odd_component(p: &Path) -> Option<String> {
    p.components().find_map(|c| match c {
        Component::Normal(name) => odd_name(&name.to_string_lossy()),
        _ => None,
    })
}

fn odd_name(name: &str) -> Option<String> {
    // S9: streams, device names and the dropped trailing dot or space are Windows' own; on
    // Linux these are ordinary names.
    if cfg!(not(windows)) {
        return None;
    }
    if name.contains(':') {
        return Some("names a hidden data stream".to_owned());
    }
    if is_device_name(name) {
        return Some("names a device, not a file".to_owned());
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Some("has a name ending in a dot or a space".to_owned());
    }
    None
}

/// [`odd_component`] for the path as typed: Windows quietly drops a trailing dot or space when
/// it makes a path absolute, so `folder.` would otherwise pass as `folder`. `.` and `..` are
/// left to the normal checks.
fn odd_text(s: &str) -> Option<String> {
    // Skips `C:` (S9: only on Windows; a Linux root is one `/`, which the split drops).
    let rest = if cfg!(windows) && is_drive_absolute(s) {
        &s[2..]
    } else {
        s
    };
    rest.split(['\\', '/'])
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .find_map(odd_name)
}

/// A device or verbatim path (`\\?\`, `\\.\`) or a network path (`\\server`, `//server`).
pub(crate) fn is_unc_like(s: &str) -> bool {
    s.starts_with("\\\\") || s.starts_with("//") || s.starts_with("\\/") || s.starts_with("/\\")
}

/// `C:\…` or `C:/…` (Observatory: a drive-relative `\folder` is not accepted). Linux: `/…`.
fn is_drive_absolute(s: &str) -> bool {
    root_len(s) != 0
}

/// LOCAL's `.replace(/^"(.*)"$/, '$1')`.
fn unquote(s: &str) -> &str {
    s.strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .unwrap_or(s)
}

/// `fs.realpath` as Node prints it: the real path, without Windows' `\\?\` prefix. A network
/// target comes back as an error.
pub fn real_path(p: &Path) -> std::io::Result<PathBuf> {
    let real = fs::canonicalize(p)?;
    let s = real.to_string_lossy();
    if let Some(rest) = s.strip_prefix("\\\\?\\") {
        if rest.starts_with("UNC\\") {
            return Err(std::io::Error::other("a network location"));
        }
        return Ok(PathBuf::from(rest));
    }
    Ok(real)
}

// ---------- which folders may be allowed ----------

/// System folders that can never be allowed, and the home folder (LOCAL's `blockedRoots`).
/// Only these path-locating variables are read, the same ones LOCAL reads; their values are
/// never logged.
#[cfg(windows)]
fn blocked_roots() -> (Option<PathBuf>, Vec<PathBuf>) {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let home = var("USERPROFILE");
    let mut inside = vec![
        var("SystemRoot")
            .or_else(|| var("windir"))
            .unwrap_or_else(|| PathBuf::from("C:\\Windows")),
        var("ProgramFiles").unwrap_or_else(|| PathBuf::from("C:\\Program Files")),
        var("ProgramFiles(x86)").unwrap_or_else(|| PathBuf::from("C:\\Program Files (x86)")),
        var("ProgramData").unwrap_or_else(|| PathBuf::from("C:\\ProgramData")),
    ];
    inside.extend(var("ProgramW6432"));
    if let Some(h) = &home {
        inside.push(h.join("AppData"));
    }
    inside.extend(var("APPDATA"));
    inside.extend(var("LOCALAPPDATA"));
    (home, inside)
}

/// S9, Linux: the home folder (`$HOME`, only when it is a full path) and the folders that can
/// never be allowed: the system's own and the home folder's settings and caches. Only `HOME`
/// is read; its value is never logged.
#[cfg(not(windows))]
fn blocked_roots() -> (Option<PathBuf>, Vec<PathBuf>) {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute() && h.parent().is_some());
    let mut inside: Vec<PathBuf> = LINUX_SYSTEM_FOLDERS.iter().map(PathBuf::from).collect();
    if let Some(h) = &home {
        inside.extend(
            [".config", ".local", ".cache", ".var", "snap"]
                .iter()
                .map(|d| h.join(d)),
        );
    }
    (home, inside)
}

/// S9: Linux's system folders (and `/tmp`, which every account can write to).
#[cfg(not(windows))]
const LINUX_SYSTEM_FOLDERS: &[&str] = &[
    "/bin", "/boot", "/dev", "/etc", "/lib", "/lib32", "/lib64", "/libx32", "/opt", "/proc",
    "/root", "/run", "/sbin", "/snap", "/sys", "/tmp", "/usr", "/var",
];

/// S9: where Linux puts other drives, and how many parts a drive's own folder has there
/// (`/mnt/<drive>`, `/media/<you>/<drive>`). These folders and the drives themselves are
/// refused like a whole drive.
#[cfg(not(windows))]
const LINUX_DRIVE_FOLDERS: &[(&str, usize)] = &[("/mnt", 3), ("/media", 4)];

pub const ADD_TYPE_PATH: &str = "Type or paste a folder path.";

/// The refusal for a path that is not a full one, with an example for this system.
const USE_FULL_PATH: &str = if cfg!(windows) {
    "Use the full path, for example C:\\Projects\\MyProject."
} else {
    "Use the full path, for example /home/you/Projects/MyProject."
};

/// The refusal for a system folder, naming this system's.
const SYSTEM_FOLDERS: &str = if cfg!(windows) {
    "System folders (Windows, Program Files, ProgramData, AppData) can’t be allowed."
} else {
    "System folders (/etc, /usr, /var and the like) and the hidden settings folders in your home folder (~/.config, ~/.local, ~/.cache) can’t be allowed."
};

/// The folder that holds every home folder, refused when `$HOME`/`USERPROFILE` is unknown.
const HOMES: &str = if cfg!(windows) { "C:\\Users" } else { "/home" };

/// Checks a folder the owner wants to allow. Returns its real path, or the reason it can't be
/// allowed (LOCAL's wording).
pub fn check_folder_to_allow(input: &str) -> Result<String, String> {
    if input.trim().is_empty() || js_len(input) > 1000 {
        return Err(ADD_TYPE_PATH.to_owned());
    }
    let raw = unquote(input.trim());
    if is_unc_like(raw) {
        return Err("Network folders can’t be allowed. Use a folder on this PC.".to_owned());
    }
    if !is_drive_absolute(raw) {
        return Err(USE_FULL_PATH.to_owned());
    }
    let p = norm(Path::new(raw));
    if let Some(why) = odd_text(raw).or_else(|| odd_component(&p)) {
        return Err(format!(
            "That path {why}, so it can’t be allowed. Use a plain folder path."
        ));
    }
    #[cfg(windows)]
    let whole_drive = p.parent().is_none() || key(&p).len() <= 3;
    #[cfg(not(windows))]
    let whole_drive = p.parent().is_none()
        || LINUX_DRIVE_FOLDERS
            .iter()
            .any(|(d, parts)| is_within(&p, Path::new(d)) && p.components().count() <= *parts);
    if whole_drive {
        return Err("A whole drive can’t be allowed. Pick a folder inside it.".to_owned());
    }
    // S9: a folder on a network file system (NFS, SMB, SSHFS…) is refused on Linux. The check
    // reads the local mount table only.
    #[cfg(not(windows))]
    if win_fs::is_network_drive(&p) {
        return Err("Network folders can’t be allowed. Use a folder on this PC.".to_owned());
    }
    let (home, inside) = blocked_roots();
    match &home {
        Some(home) if is_within(home, &p) => {
            return Err("Your whole home folder (or a folder that contains it) can’t be allowed. Pick a smaller folder, like a project folder.".to_owned());
        }
        // Without a known home folder, refuse C:\Users (Linux: /home) and anything above it.
        None if is_within(Path::new(HOMES), &p) => {
            return Err("Your whole home folder (or a folder that contains it) can’t be allowed. Pick a smaller folder, like a project folder.".to_owned());
        }
        _ => {}
    }
    for b in &inside {
        if is_within(&p, b) || is_within(b, &p) {
            return Err(SYSTEM_FOLDERS.to_owned());
        }
    }
    for c in p.components() {
        let Component::Normal(part) = c else { continue };
        let part = part.to_string_lossy();
        if is_secret_name(&part, true) || is_secret_name(&part, false) {
            return Err(format!(
                "“{part}” is a folder that can hold secrets (keys, passwords or browser data), so it can’t be allowed."
            ));
        }
        if is_hidden_name(&part) {
            return Err(format!(
                "“{part}” is a hidden folder (its name starts with a dot), so it can’t be allowed."
            ));
        }
    }
    let Ok(st) = fs::symlink_metadata(&p) else {
        return Err("That folder doesn’t exist.".to_owned());
    };
    if win_fs::is_link(&st) {
        return Err("That is a link (shortcut) to another place, so it can’t be allowed. Add the real folder instead.".to_owned());
    }
    if !st.is_dir() {
        return Err("That is a file, not a folder.".to_owned());
    }
    let Ok(real) = real_path(&p) else {
        return Err("That folder can’t be opened.".to_owned());
    };
    if key(&real) != key(&p) {
        return Err("That folder is reached through a link, so it can’t be allowed. Add the real folder instead.".to_owned());
    }
    Ok(real.to_string_lossy().into_owned())
}

/// S16: checks one file picked for a knowledge collection, by the same rules as a
/// folder, except that it may sit anywhere outside the system folders: only this file is read,
/// its folder is not allowed. Returns its real path and the top of its drive, which
/// [`check_handle`] takes as the root.
pub(crate) fn check_file_to_read(path: &Path) -> Result<(PathBuf, PathBuf), String> {
    let p = check_path_text(path)?;
    let Some(top) = p.ancestors().last().map(Path::to_path_buf) else {
        return Err(USE_FULL_PATH.to_owned());
    };
    let opened = open_exact(&p).map_err(|e| match e {
        OpenFail::Refused(r) => r.0,
        OpenFail::Io(e) if e.kind() == std::io::ErrorKind::NotFound => {
            "The file is not there any more.".to_owned()
        }
        OpenFail::Io(e) => format!("It could not be opened ({e})."),
    })?;
    if opened.dir {
        return Err("That is a folder, not a file.".to_owned());
    }
    check_handle(&opened, &p, &top).map_err(|r| r.0)?;
    Ok((p, top))
}

/// S16: the rules that look only at a path's text (and this PC's own list of drives), for a
/// stored path that may come from another PC's backup: nothing is asked of the disk or the
/// network before they pass. Returns the path in its plain form.
pub(crate) fn check_path_text(path: &Path) -> Result<PathBuf, String> {
    let raw = path.to_string_lossy();
    if js_len(&raw) > 1000 {
        return Err("Its path is too long.".to_owned());
    }
    let p = norm(path);
    if is_unc_like(&raw) || win_fs::is_network_drive(&p) {
        return Err("It is on a network drive. Use one on this PC.".to_owned());
    }
    if !is_drive_absolute(&raw) {
        return Err(USE_FULL_PATH.to_owned());
    }
    if let Some(why) = odd_text(&raw).or_else(|| odd_component(&p)) {
        return Err(format!("Its path {why}, so it is never read."));
    }
    if blocked_roots().1.iter().any(|b| is_within(&p, b)) {
        return Err("It is in a system folder, so it is never read.".to_owned());
    }
    Ok(p)
}

// ---------- paths asked for by the model ----------

/// A path inside an allowed folder, checked link by link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allowed {
    pub abs: PathBuf,
    pub root: PathBuf,
}

/// Resolves a path the model asked for. It must be inside one allowed folder, and no part of it
/// may be a link, a secret or (Observatory) hidden, a system item or a cloud placeholder.
pub fn resolve_allowed(folders: &[String], requested: &str) -> Result<Allowed, Refused> {
    if folders.is_empty() {
        return Err(Refused::new(
            "No folders are allowed. The owner can add some in Developer mode.",
        ));
    }
    if js_len(requested) > 1000 {
        return Err(Refused::new("Give a path as text."));
    }
    let trimmed = unquote(requested.trim());
    let req = if trimmed.is_empty() { "." } else { trimmed };
    if is_unc_like(req) {
        return Err(Refused::new("Network paths are not allowed."));
    }
    let absolute = is_drive_absolute(req) || req.starts_with(is_sep);
    let candidates: Vec<PathBuf> = if absolute {
        vec![norm(Path::new(req))]
    } else {
        folders
            .iter()
            .map(|f| norm(&Path::new(f).join(req)))
            .collect()
    };
    let single_candidate = candidates.len() == 1;
    let mut found: Option<Allowed> = None;
    let mut first: Option<Allowed> = None;
    for c in candidates {
        let Some(r) = folders.iter().find(|f| is_within(&c, Path::new(f))) else {
            continue;
        };
        let pick = Allowed {
            abs: c.clone(),
            root: PathBuf::from(r),
        };
        // With a single candidate, let the component walk check it before probing the leaf.
        if single_candidate || fs::symlink_metadata(&c).is_ok() {
            found = Some(pick);
            break;
        }
        first.get_or_insert(pick);
    }
    let Some(Allowed { abs, root }) = found.or(first) else {
        return Err(Refused::new(format!(
            "Refused: {requested} is outside the allowed folders."
        )));
    };
    if let Some(why) = odd_text(req).or_else(|| odd_component(&abs)) {
        return Err(Refused::new(format!(
            "Refused: {requested} {why}, so it is never read."
        )));
    }
    // Security review 2026-12-09: `ENV~1` is another name for `.env`. Refuse typed 8.3 short
    // names outright (defence in depth; the real path is checked again below).
    if has_short_name(req) {
        return Err(Refused::new(format!(
            "Refused: {requested} uses a short (8.3) name; use the file's full name."
        )));
    }

    // Walk from the allowed folder down to the target: no links, no secrets, nothing hidden.
    // `abs` is inside `root` (checked above), so its extra components are the way down.
    let root_norm = norm(&root);
    let parts: Vec<String> = abs
        .components()
        .skip(root_norm.components().count())
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let mut cur = root_norm.clone();
    for i in 0..=parts.len() {
        if i > 0 {
            cur.push(&parts[i - 1]);
        }
        let Ok(st) = fs::symlink_metadata(&cur) else {
            return Err(Refused::new(format!("Not found: {}", abs.display())));
        };
        if win_fs::is_link(&st) {
            return Err(Refused::new(format!(
                "Refused: {} is a link (shortcut); links are never followed.",
                cur.display()
            )));
        }
        if i > 0 && is_secret_name(&parts[i - 1], st.is_dir()) {
            return Err(Refused::new(format!(
                "Refused: {} may hold secrets, so it is never read.",
                cur.display()
            )));
        }
        if i > 0 && (win_fs::is_hidden_or_system(&st) || is_hidden_name(&parts[i - 1])) {
            return Err(Refused::new(format!(
                "Refused: {} is a hidden or system item, so it is never read.",
                cur.display()
            )));
        }
        if win_fs::is_offline(&st) {
            return Err(Refused::new(format!(
                "Refused: {} is stored online (a cloud placeholder), so it is never read.",
                cur.display()
            )));
        }
    }
    let real = real_path(&abs).unwrap_or_else(|_| abs.clone());
    if !is_within(&real, &root) {
        return Err(Refused::new(format!(
            "Refused: {requested} is outside the allowed folders."
        )));
    }
    check_real_parts(&real, &root)?;
    Ok(Allowed { abs, root })
}

/// True when a typed path has a component with `~` followed by a digit (`ENV~1`,
/// `CREDEN~1.JSO`): Windows' 8.3 short names, which would get past the name rules.
pub fn has_short_name(typed: &str) -> bool {
    typed
        .as_bytes()
        .windows(2)
        .any(|w| w[0] == b'~' && w[1].is_ascii_digit())
}

/// Security review 2026-12-09: the secret, hidden and link rules again, on every component
/// of the CANONICAL path (Windows gives it with long names), so a short name such as
/// `SSH~1\ID_ED2~1` is judged by its real name `.ssh\id_ed25519`. `real` is inside `root`.
pub(crate) fn check_real_parts(real: &Path, root: &Path) -> Result<(), Refused> {
    let real_root = real_path(root).unwrap_or_else(|_| norm(root));
    if !is_within(real, &real_root) {
        return Err(Refused::new(format!(
            "Refused: {} is outside the allowed folders.",
            real.display()
        )));
    }
    let mut cur = norm(&real_root);
    for part in real.components().skip(cur.components().count()) {
        cur.push(part.as_os_str());
        let name = part.as_os_str().to_string_lossy();
        let Ok(st) = fs::symlink_metadata(&cur) else {
            return Err(Refused::new(format!("Not found: {}", real.display())));
        };
        if win_fs::is_link(&st) {
            return Err(Refused::new(format!(
                "Refused: {} is a link (shortcut); links are never followed.",
                cur.display()
            )));
        }
        if is_secret_name(&name, st.is_dir()) {
            return Err(Refused::new(format!(
                "Refused: {} may hold secrets, so it is never read.",
                cur.display()
            )));
        }
        if win_fs::is_hidden_or_system(&st) || is_hidden_name(&name) {
            return Err(Refused::new(format!(
                "Refused: {} is a hidden or system item, so it is never read.",
                cur.display()
            )));
        }
    }
    Ok(())
}

// ---------- opening once, then checking the handle (review 2026-12-09, 03 F6 / R8) ----------
//
// `resolve_allowed` checks a path by name. Opening that name later could land somewhere else if
// a folder on the way was swapped for a junction in between. So every read in `dev/` opens the
// path ONCE ([`open_exact`] / [`open_allowed`]), checks what the open handle really is (its
// final path, its attributes and its link count) and reads through that same handle.

/// Why a path could not be opened for reading.
#[derive(Debug)]
pub enum OpenFail {
    Refused(Refused),
    Io(std::io::Error),
}

impl From<Refused> for OpenFail {
    fn from(r: Refused) -> Self {
        Self::Refused(r)
    }
}

/// Opens `logical` once without following a link in its last part, and refuses it unless the
/// open handle IS that path: not a link or cloud placeholder, and with a final path equal to
/// `logical` (ignoring case). A folder on the way swapped for a junction gives a different
/// final path, so it is refused.
pub fn open_exact(logical: &Path) -> Result<win_fs::Opened, OpenFail> {
    let opened = win_fs::open_no_follow(logical).map_err(OpenFail::Io)?;
    if opened.link {
        return Err(Refused::new(format!(
            "Refused: {} is a link (shortcut); links are never followed.",
            logical.display()
        ))
        .into());
    }
    if opened.offline {
        return Err(Refused::new(format!(
            "Refused: {} is stored online (a cloud placeholder), so it is never read.",
            logical.display()
        ))
        .into());
    }
    if key(&opened.final_path) != key(logical) {
        return Err(Refused::new(format!(
            "Refused: {} is reached through a link, so it is never read.",
            logical.display()
        ))
        .into());
    }
    Ok(opened)
}

/// [`open_exact`] for a path [`resolve_allowed`] accepted, plus the folder rules again on the
/// handle's final path: inside the allowed folder, and no secret, hidden or linked part.
pub fn open_allowed(place: &Allowed) -> Result<win_fs::Opened, OpenFail> {
    #[cfg(test)]
    run_after_resolve_hook();
    let opened = open_exact(&place.abs)?;
    let real = &opened.final_path;
    if !is_within(real, &place.root) {
        return Err(Refused::new(format!(
            "Refused: {} is outside the allowed folders.",
            place.abs.display()
        ))
        .into());
    }
    if opened.hidden_or_system && key(real) != key(&place.root) {
        return Err(Refused::new(format!(
            "Refused: {} is a hidden or system item, so it is never read.",
            place.abs.display()
        ))
        .into());
    }
    check_real_parts(real, &place.root)?;
    Ok(opened)
}

// ---------- H2: paths for changes ----------

/// H2: the checks [`open_allowed`] makes, on a handle someone else opened (the write tools open
/// their own handles, for writing or creating): not a link or cloud placeholder, exactly
/// `logical`, inside `root`, and no secret, hidden or linked part on the way.
pub fn check_handle(opened: &win_fs::Opened, logical: &Path, root: &Path) -> Result<(), Refused> {
    if opened.link {
        return Err(Refused::new(format!(
            "Refused: {} is a link (shortcut); links are never followed.",
            logical.display()
        )));
    }
    if opened.offline {
        return Err(Refused::new(format!(
            "Refused: {} is stored online (a cloud placeholder), so it is never changed.",
            logical.display()
        )));
    }
    if key(&opened.final_path) != key(logical) {
        return Err(Refused::new(format!(
            "Refused: {} is reached through a link, so it is never changed.",
            logical.display()
        )));
    }
    let real = &opened.final_path;
    if !is_within(real, root) {
        return Err(Refused::new(format!(
            "Refused: {} is outside the allowed folders.",
            logical.display()
        )));
    }
    if opened.hidden_or_system && key(real) != key(root) {
        return Err(Refused::new(format!(
            "Refused: {} is a hidden or system item, so it is never changed.",
            logical.display()
        )));
    }
    check_real_parts(real, root)
}

/// A path that does not exist yet, inside an allowed folder: the deepest folder on the way that
/// does exist (`base`, checked like any path the model asks for) and the names still missing
/// below it, the last being the new item itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewPlace {
    pub abs: PathBuf,
    pub root: PathBuf,
    pub base: PathBuf,
    pub missing: Vec<String>,
}

/// Where a path the model wants to create or change lands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// It exists (checked as [`resolve_allowed`] checks it).
    Existing(Allowed),
    /// It doesn't exist yet.
    New(NewPlace),
}

pub(crate) const WORKSPACE_ROOT_HINT: &str =
    "`.` names the workspace root. Use a path relative to it.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathTarget {
    Folder,
    File,
    Edit,
    Write,
}

/// Strip one redundant workspace name only when the original is missing in every root.
/// Return an absolute path so the normal resolver cannot pick a different workspace.
pub(crate) fn redundant_root(
    folders: &[String],
    requested: &str,
    target: PathTarget,
) -> Result<Option<Allowed>, Refused> {
    let mut parts = Path::new(requested).components();
    let Some(Component::Normal(first)) = parts.next() else {
        return Ok(None);
    };
    let tail = parts.as_path();
    if !tail.components().all(|p| matches!(p, Component::Normal(_))) {
        return Ok(None);
    }
    let mut matching = folders
        .iter()
        .filter(|root| Path::new(root).file_name() == Some(first));
    let Some(root) = matching.next() else {
        return Ok(None);
    };
    for folder in folders {
        let only = std::slice::from_ref(folder);
        let Ok(Place::New(original)) = resolve_place(only, requested) else {
            return Ok(None);
        };
        let missing = original.base.join(&original.missing[0]);
        if !matches!(fs::symlink_metadata(missing), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            || matches!(target, PathTarget::Edit | PathTarget::Write) && original.missing.len() == 1
        {
            return Ok(None);
        }
    }
    if matching.next().is_some() {
        return Err(Refused::new(
            "Refused: more than one workspace folder matches that leading name.",
        ));
    }

    let candidate = Path::new(root).join(tail);
    let Some(text) = candidate.to_str() else {
        return Ok(None);
    };
    let mut folder = target == PathTarget::Folder;
    let (place, open_at) = match resolve_allowed(folders, text) {
        Ok(place) => (place.clone(), place),
        Err(e) if !e.0.starts_with("Not found:") => return Err(e),
        Err(_) if target != PathTarget::Write => return Ok(None),
        Err(_) => match resolve_place(folders, text)? {
            Place::New(new) if new.missing.len() == 1 => {
                folder = true;
                (
                    Allowed {
                        abs: new.abs,
                        root: new.root.clone(),
                    },
                    Allowed {
                        abs: new.base,
                        root: new.root,
                    },
                )
            }
            _ => return Ok(None),
        },
    };
    if key(&place.root) != key(Path::new(root)) {
        return Err(Refused::new(
            "Refused: the corrected path belongs to a different workspace folder.",
        ));
    }
    match open_allowed(&open_at) {
        Ok(opened) if opened.dir == folder => Ok(Some(place)),
        Ok(_) | Err(OpenFail::Io(_)) => Ok(None),
        Err(OpenFail::Refused(e)) => Err(e),
    }
}

/// H2: [`resolve_allowed`] for a path that may not exist yet. The same text rules apply (no
/// network, device or stream names, no 8.3 short names, inside one allowed folder); every
/// folder that exists on the way is checked as a read would check it, and every missing name
/// must not be a secret, a hidden name or a name Windows treats specially. The allowed folder
/// itself is never a target.
pub fn resolve_place(folders: &[String], requested: &str) -> Result<Place, Refused> {
    match resolve_allowed(folders, requested) {
        Ok(place) => {
            if key(&place.abs) == key(&place.root) {
                return Err(Refused::new(
                    "Refused: that is the allowed folder itself; name a file or folder inside it.",
                ));
            }
            return Ok(Place::Existing(place));
        }
        Err(r) if !r.0.starts_with("Not found") => return Err(r),
        Err(_) => {}
    }
    let trimmed = unquote(requested.trim());
    if trimmed.is_empty() || trimmed == "." {
        return Err(Refused::new("Give the path of a file or folder."));
    }
    let absolute = is_drive_absolute(trimmed) || trimmed.starts_with(is_sep);
    let candidates: Vec<PathBuf> = if absolute {
        vec![norm(Path::new(trimmed))]
    } else {
        folders
            .iter()
            .map(|f| norm(&Path::new(f).join(trimmed)))
            .collect()
    };
    // The first candidate inside an allowed folder whose parent exists, else the first inside.
    let inside: Vec<(PathBuf, PathBuf)> = candidates
        .into_iter()
        .filter_map(|c| {
            folders
                .iter()
                .find(|f| is_within(&c, Path::new(f)))
                .map(|r| (c, PathBuf::from(r)))
        })
        .collect();
    let preferred = if inside.len() > 1 {
        inside
            .iter()
            .find(|(c, _)| c.parent().is_some_and(|p| fs::symlink_metadata(p).is_ok()))
    } else {
        None
    };
    let Some((abs, root)) = preferred.or(inside.first()).cloned() else {
        return Err(Refused::new(format!(
            "Refused: {requested} is outside the allowed folders."
        )));
    };
    if key(&abs) == key(&root) {
        return Err(Refused::new(
            "Refused: that is the allowed folder itself; name a file or folder inside it.",
        ));
    }
    let root_norm = norm(&root);
    let parts: Vec<String> = abs
        .components()
        .skip(root_norm.components().count())
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    // The deepest existing folder on the way (at least the allowed folder itself).
    let mut base = root_norm.clone();
    let mut existing = 0;
    for p in &parts {
        let next = base.join(p);
        if fs::symlink_metadata(&next).is_err() {
            break;
        }
        base = next;
        existing += 1;
    }
    let missing: Vec<String> = parts[existing..].to_vec();
    if missing.is_empty() {
        // It appeared between the two checks: let the caller try again.
        return Err(Refused::new(format!(
            "Refused: {requested} changed while it was being checked. Try again."
        )));
    }
    for name in &missing {
        if let Some(why) = odd_name(name) {
            return Err(Refused::new(format!("Refused: {requested} {why}.")));
        }
        if has_short_name(name) {
            return Err(Refused::new(format!(
                "Refused: {requested} uses a short (8.3) name; use the full name."
            )));
        }
        // Whether it will be a file or a folder, neither kind of secret name is created.
        if is_secret_name(name, true) || is_secret_name(name, false) {
            return Err(Refused::new(format!(
                "Refused: {name} is a name that may hold secrets, so it is never created."
            )));
        }
        if is_hidden_name(name) {
            return Err(Refused::new(format!(
                "Refused: {name} is a hidden name, so it is never created."
            )));
        }
    }
    // The existing part is checked like any path the model asks for.
    let base_text = base.to_string_lossy().into_owned();
    let checked = resolve_allowed(folders, &base_text)?;
    if key(&checked.root) != key(&root) {
        return Err(Refused::new(format!(
            "Refused: {requested} is outside the allowed folders."
        )));
    }
    Ok(Place::New(NewPlace {
        abs,
        root,
        base,
        missing,
    }))
}

#[cfg(test)]
thread_local! {
    /// Test hook: runs once between `resolve_allowed` and the open in [`open_allowed`], so a
    /// test can swap a folder for a junction in exactly that window.
    pub static AFTER_RESOLVE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn run_after_resolve_hook() {
    if let Some(f) = AFTER_RESOLVE.with(|h| h.borrow_mut().take()) {
        f();
    }
}

// ---------- stored folders, checked again (security review 2026-12-09) ----------

/// A stored allowed folder that the rules refuse, with the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefusedFolder {
    pub path: String,
    pub reason: String,
}

/// Splits stored `allowedFolders` into the ones still allowed and the ones the rules refuse.
/// `settings.json` can be edited by hand (or was imported by an older build), so the list is
/// never trusted: every turn and every settings read runs each folder through
/// [`check_folder_to_allow`] again. A network path or a whole drive is refused before the
/// disk is touched.
pub fn split_allowed(stored: &[String]) -> (Vec<String>, Vec<RefusedFolder>) {
    let mut ok = Vec::new();
    let mut refused = Vec::new();
    for f in stored {
        match check_folder_to_allow(f) {
            Ok(real) if key(Path::new(&real)) == key(Path::new(f)) => ok.push(f.clone()),
            Ok(real) => refused.push(RefusedFolder {
                path: f.clone(),
                reason: format!("Not saved as its real path ({real}). Remove it and add it again."),
            }),
            Err(reason) => refused.push(RefusedFolder {
                path: f.clone(),
                reason,
            }),
        }
    }
    (ok, refused)
}

/// The stored folders that may be used (see [`split_allowed`]).
pub fn usable_folders(stored: &[String]) -> Vec<String> {
    split_allowed(stored).0
}

/// Developer mode as the core decides it, sent with every settings reply as `developer`, so the
/// page has one source (review 03 F7/R9, 07 G10): the composer bar, its folder chips, the empty
/// chat screen and Settings › Developer all render this instead of the stored list.
///
/// - `requested`: the mode switch is on Developer.
/// - `usableFolders`: the stored folders the rules accept, the only ones a turn may read
///   (the same rule as `resolve_setup`).
/// - `refusedCount`: stored folders the rules refuse (named in `refusedFolders`).
/// - `active`: a turn would run file lookups if the model can use tools; the page adds the
///   model's tool support from `models_details`, which the core also answers.
/// - `reason`: `"chat"`, `"noFolders"`, `"refusedFolders"` (every stored folder is refused)
///   or `"on"`.
pub fn developer_state(mode: &str, stored: &[String]) -> serde_json::Value {
    let (usable, refused) = split_allowed(stored);
    let requested = mode == "developer";
    let reason = if !requested {
        "chat"
    } else if !usable.is_empty() {
        "on"
    } else if refused.is_empty() {
        "noFolders"
    } else {
        "refusedFolders"
    };
    serde_json::json!({
        "requested": requested,
        "active": requested && !usable.is_empty(),
        "reason": reason,
        "usableFolders": usable,
        "refusedCount": refused.len(),
    })
}

#[cfg(test)]
mod secret_name_tests {
    use super::is_secret_name;

    /// H5 review: names added to the secret list (shared by every read tool and the
    /// workspace context), in any letter case; look-alikes that hold no secrets stay visible.
    #[test]
    fn terraform_service_account_and_wordpress_settings_are_secret() {
        for name in [
            "terraform.tfvars",
            "prod.auto.tfvars",
            "vars.tfvars.json",
            "my-service-account.json",
            "gcp_service_account_key.json",
            "Project-Service-Account-1234.JSON",
            "wp-config.php",
            "WP-Config.PHP",
        ] {
            assert!(is_secret_name(name, false), "{name}");
        }
        for name in [
            "main.tf",
            "variables.tf",
            "service-account.md",
            "wp-config-sample.php",
            "package.json",
        ] {
            assert!(!is_secret_name(name, false), "{name}");
        }
    }
}
