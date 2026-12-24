//! What counts as Observatory's state (S3, owner decision D9), as one allow-list shared by the
//! backup (what is copied), the restore (what a manifest may name) and the migrations.
//!
//! A path is relative to the data folder, `/`-separated, and must match one of these:
//!
//! | Store | Paths |
//! |---|---|
//! | chats | `chats/<24 hex>.json`, `chats/damaged/<name>` |
//! | uploads | `uploads/<id>.<json\|pdf\|png\|jpg\|txt>`, `uploads/orphans/<name>` |
//! | settings | `settings.json`, `settings.damaged*.json` |
//! | skills | `skills/<up to three folders deep>`, `skills-audit.jsonl`, `skills-audit.old.jsonl` |
//! | trash | `trash/<24 hex>/entry.json`, `.../chat.json`, `.../uploads/<upload file>` |
//! | knowledge | `knowledge/<24 hex>/collection.json`, `.../<24 hex>.json`, `.../*.damaged-*.json` |
//! | workflows | `workflows/picks.json`, `workflows/<24 hex>/workflow.json`, `.../run-*.json`, `.../*.damaged-*.json` |
//! | memory | `memory/about.json`, `memory/project-<24 hex>.json`, `memory/*.damaged-*.json` |
//! | manifest | `observatory-data.json` |
//!
//! Everything else is left out on purpose: logs, exports, the lock file, temporary files,
//! automatic backups, a staged restore, and any file this build does not know. Because this is
//! an allow-list, a credential store added later is excluded by default; it would have to be
//! added here deliberately.
//!
//! Each part of a path must be a plain Windows file name: not empty, not `.` or `..`, none of
//! `\ / : * ? " < > |` or control characters, no trailing dot or space, not a device name
//! (`CON`, `NUL`, `COM1`…), at most 255 characters; the whole path at most 400. So a manifest
//! can never name an absolute path, a drive, a UNC share, an alternate data stream or a path
//! that climbs out of the data folder.

use crate::win_fs::is_link;
use observatory_chats::{is_temp_name, is_upload_id, is_valid_chat_id};
use std::fs;
use std::path::{Path, PathBuf};

/// Which part of the app's state a path belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Store {
    Chats,
    Uploads,
    Settings,
    Skills,
    Trash,
    /// S16: knowledge collections (passages and vectors, never the source files).
    Knowledge,
    /// S17: workflows and their last runs.
    Workflows,
    /// H7: notes about each project and about me.
    Memory,
    Manifest,
}

impl Store {
    pub fn name(self) -> &'static str {
        match self {
            Self::Chats => "chats",
            Self::Uploads => "uploads",
            Self::Settings => "settings",
            Self::Skills => "skills",
            Self::Trash => "trash",
            Self::Knowledge => "knowledge",
            Self::Workflows => "workflows",
            Self::Memory => "memory",
            Self::Manifest => "manifest",
        }
    }
}

const MAX_PART: usize = 255;
const MAX_PATH: usize = 400;
const UPLOAD_EXTS: [&str; 5] = ["json", "pdf", "png", "jpg", "txt"];

/// Folders at the top of the data folder that hold state.
pub const STATE_FOLDERS: [&str; 7] = [
    "chats",
    "uploads",
    "skills",
    "trash",
    "knowledge",
    "workflows",
    "memory",
];

/// Why one part of a path is not a plain file name, if it is not.
fn bad_part(part: &str) -> Option<&'static str> {
    if part.is_empty() {
        return Some("an empty name");
    }
    if part == "." || part == ".." {
        return Some("a name that leaves its folder");
    }
    if part.chars().count() > MAX_PART {
        return Some("a name that is too long");
    }
    if part
        .chars()
        .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c))
    {
        return Some("a character Windows does not allow in a file name");
    }
    if part.ends_with('.') || part.ends_with(' ') {
        return Some("a name ending in a dot or a space");
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if device {
        return Some("a Windows device name");
    }
    None
}

fn upload_file_name(name: &str) -> bool {
    name.split_once('.')
        .is_some_and(|(id, ext)| is_upload_id(id) && UPLOAD_EXTS.contains(&ext))
}

/// Checks a relative path (from a backup manifest, or found in the data folder) against the
/// allow-list. Returns its store, or the plain-English reason it is refused.
pub fn check_rel_path(rel: &str) -> Result<Store, String> {
    if rel.is_empty() || rel.chars().count() > MAX_PATH {
        return Err("the path is empty or too long".to_owned());
    }
    if rel.starts_with('/') || rel.contains('\\') {
        return Err("the path is not relative to the data folder".to_owned());
    }
    let parts: Vec<&str> = rel.split('/').collect();
    for part in &parts {
        if let Some(why) = bad_part(part) {
            return Err(format!("the path has {why}"));
        }
    }
    let last = parts.last().copied().unwrap_or_default();
    if is_temp_name(last) {
        return Err("it is a temporary file".to_owned());
    }
    let not_state = || Err("it is not part of Observatory's data".to_owned());
    match parts.as_slice() {
        ["chats", name] => match name.strip_suffix(".json") {
            Some(id) if is_valid_chat_id(id) => Ok(Store::Chats),
            _ => not_state(),
        },
        ["chats", "damaged", _] => Ok(Store::Chats),
        ["uploads", name] if upload_file_name(name) => Ok(Store::Uploads),
        ["uploads", "orphans", _] => Ok(Store::Uploads),
        ["settings.json"] => Ok(Store::Settings),
        [name] if name.starts_with("settings.damaged") && name.ends_with(".json") => {
            Ok(Store::Settings)
        }
        ["skills-audit.jsonl"] | ["skills-audit.old.jsonl"] => Ok(Store::Skills),
        ["skills", rest @ ..] if (1..=3).contains(&rest.len()) => Ok(Store::Skills),
        ["trash", entry, "entry.json" | "chat.json"] if is_valid_chat_id(entry) => Ok(Store::Trash),
        ["trash", entry, "uploads", name] if is_valid_chat_id(entry) && upload_file_name(name) => {
            Ok(Store::Trash)
        }
        ["knowledge", id, name]
            if is_valid_chat_id(id) && crate::knowledge::store::is_store_file(name) =>
        {
            Ok(Store::Knowledge)
        }
        ["workflows", name] if crate::workflows::store::is_top_file(name) => Ok(Store::Workflows),
        ["workflows", id, name]
            if is_valid_chat_id(id) && crate::workflows::store::is_store_file(name) =>
        {
            Ok(Store::Workflows)
        }
        ["memory", name] if crate::memory::store::is_store_file(name) => Ok(Store::Memory),
        ["observatory-data.json"] => Ok(Store::Manifest),
        _ => not_state(),
    }
}

/// Whether a top-level name in the data folder belongs to the state a restore replaces.
pub fn is_state_top(name: &str) -> bool {
    STATE_FOLDERS.contains(&name) || check_rel_path(name).is_ok()
}

/// `rel` (`/`-separated) under `base`.
pub fn join_rel(base: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .fold(base.to_path_buf(), |p, part| p.join(part))
}

/// One file of the state found in the data folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub rel: String,
    pub store: Store,
    pub bytes: u64,
}

/// What [`collect`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Collected {
    /// State files, sorted by path.
    pub files: Vec<Found>,
    /// Files and folders inside the state folders that were left out, with the reason (links
    /// are never followed; unknown files are not state).
    pub skipped: Vec<(String, String)>,
    /// Top-level names that are not state (logs, exports, the lock file, backups…).
    pub excluded: Vec<String>,
}

/// Lists the state files under `data` (never following a link or junction). Temporary files
/// are ignored silently; anything else unexpected is listed in `skipped`.
pub fn collect(data: &Path) -> std::io::Result<Collected> {
    let mut out = Collected::default();
    let mut top: Vec<_> = fs::read_dir(data)?.flatten().collect();
    top.sort_by_key(|e| e.file_name());
    for entry in top {
        let Ok(name) = entry.file_name().into_string() else {
            out.excluded
                .push(entry.file_name().to_string_lossy().into_owned());
            continue;
        };
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if STATE_FOLDERS.contains(&name.as_str()) {
            if is_link(&meta) {
                out.skipped.push((
                    name,
                    "it is a link, and links are never followed".to_owned(),
                ));
            } else if meta.is_dir() {
                walk(&entry.path(), &name, 1, &mut out);
            } else {
                out.skipped.push((name, "it is not a folder".to_owned()));
            }
            continue;
        }
        match check_rel_path(&name) {
            Ok(store) if meta.is_file() && !is_link(&meta) => out.files.push(Found {
                rel: name,
                store,
                bytes: meta.len(),
            }),
            Ok(_) => out
                .skipped
                .push((name, "it is a link or not a plain file".to_owned())),
            Err(_) if is_temp_name(&name) => {}
            Err(_) => out.excluded.push(name),
        }
    }
    out.files.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

/// The state files of one knowledge collection as they are now (`rel`: `knowledge/<id>`).
/// Unlike [`collect`]'s list this can be made while the collection is held still.
pub fn collection_files(data: &Path, rel: &str) -> Vec<Found> {
    let dir = join_rel(data, rel);
    let mut out = Collected::default();
    if fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && !is_link(&m)) {
        walk(&dir, rel, 2, &mut out);
    }
    out.files
}

fn walk(dir: &Path, rel: &str, depth: usize, out: &mut Collected) {
    let Ok(entries) = fs::read_dir(dir) else {
        out.skipped
            .push((rel.to_owned(), "the folder could not be read".to_owned()));
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let child = format!("{rel}/{name}");
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if is_link(&meta) {
            out.skipped.push((
                child,
                "it is a link, and links are never followed".to_owned(),
            ));
        } else if meta.is_dir() {
            if depth < 4 {
                walk(&entry.path(), &child, depth + 1, out);
            } else {
                out.skipped
                    .push((child, "it is nested too deeply".to_owned()));
            }
        } else if meta.is_file() {
            match check_rel_path(&child) {
                Ok(store) => out.files.push(Found {
                    rel: child,
                    store,
                    bytes: meta.len(),
                }),
                Err(_) if is_temp_name(&name) => {}
                Err(reason) => out.skipped.push((child, reason)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    const ID: &str = "0123456789abcdef01234567";

    #[test]
    fn only_known_state_paths_pass() {
        for (ok, store) in [
            (format!("chats/{ID}.json"), Store::Chats),
            ("chats/damaged/x-2.json".to_owned(), Store::Chats),
            (format!("uploads/{ID}.pdf"), Store::Uploads),
            (format!("uploads/{ID}.json"), Store::Uploads),
            ("uploads/orphans/a.png".to_owned(), Store::Uploads),
            ("settings.json".to_owned(), Store::Settings),
            (
                "settings.damaged-20261209T101010-000Z.json".to_owned(),
                Store::Settings,
            ),
            ("skills/CORE.md".to_owned(), Store::Skills),
            ("skills/writing/tone/SKILL.md".to_owned(), Store::Skills),
            ("skills-audit.jsonl".to_owned(), Store::Skills),
            (format!("trash/{ID}/entry.json"), Store::Trash),
            (format!("trash/{ID}/uploads/{ID}.txt"), Store::Trash),
            (format!("knowledge/{ID}/collection.json"), Store::Knowledge),
            (format!("knowledge/{ID}/{ID}.json"), Store::Knowledge),
            (
                format!("knowledge/{ID}/collection.damaged-2026-12-24T10-00-00-000Z.json"),
                Store::Knowledge,
            ),
            ("workflows/picks.json".to_owned(), Store::Workflows),
            (format!("workflows/{ID}/workflow.json"), Store::Workflows),
            (format!("workflows/{ID}/run-{ID}.json"), Store::Workflows),
            (
                format!("workflows/{ID}/workflow.damaged-2026-12-24T10-00-00-000Z.json"),
                Store::Workflows,
            ),
            ("memory/about.json".to_owned(), Store::Memory),
            (format!("memory/project-{ID}.json"), Store::Memory),
            (
                "memory/about.damaged-2026-12-24T10-00-00-000Z.json".to_owned(),
                Store::Memory,
            ),
            ("observatory-data.json".to_owned(), Store::Manifest),
        ] {
            assert_eq!(check_rel_path(&ok), Ok(store), "{ok}");
        }
    }

    #[test]
    fn paths_that_escape_or_are_unknown_are_refused() {
        for bad in [
            "",
            "../settings.json",
            "chats/../../x",
            "/settings.json",
            "C:/Windows/x",
            "C:settings.json",
            "\\\\server\\share\\x",
            "//server/share/x",
            "chats\\abc.json",
            "settings.json:secret",
            "chats/./x.json",
            "skills/CON.md",
            "skills/nul",
            "skills/a /b",
            "skills/a./b",
            "skills/a/b/c/d",
            "logs/observatory.log",
            "exports/x.md",
            "observatory.lock",
            "credentials.json",
            "secrets/token",
            "backups/x/manifest.json",
            "chats/not-an-id.json",
            "chats/0123456789abcdef01234567.json.abcdef01.tmp",
            "uploads/../../x",
            "uploads/0123456789abcdef01234567.exe",
            "trash/zz/chat.json",
            "knowledge/collection.json",
            "memory/notes.json",
            "memory/project-zz.json",
            "memory/about.md",
            "memory/x/about.json",
            "knowledge/zz/collection.json",
            "knowledge/0123456789abcdef01234567/notes.pdf",
            "knowledge/0123456789abcdef01234567/x/collection.json",
            "workflows/workflow.json",
            "workflows/zz/workflow.json",
            "workflows/0123456789abcdef01234567/other.json",
            "workflows/0123456789abcdef01234567/run-x.json",
            "workflows/0123456789abcdef01234567/x/workflow.json",
            "workflow-reviews.json",
        ] {
            assert!(check_rel_path(bad).is_err(), "{bad}");
        }
        assert!(check_rel_path(&"a/".repeat(300)).is_err());
    }

    #[test]
    fn collect_takes_state_only_and_never_follows_links() {
        let tmp = TempDir::new();
        let d = &tmp.0;
        fs::create_dir_all(d.join("chats/damaged")).unwrap();
        fs::create_dir_all(d.join("logs")).unwrap();
        fs::create_dir_all(d.join("exports")).unwrap();
        fs::create_dir_all(d.join("downloads")).unwrap();
        fs::create_dir_all(d.join("skills/g/s")).unwrap();
        // S8b: the one-click install's download is never state (nor in a backup).
        fs::write(d.join("downloads/OllamaSetup.exe"), "MZ").unwrap();
        fs::write(d.join(format!("chats/{ID}.json")), "{}").unwrap();
        fs::write(d.join(format!("chats/{ID}.json.0badcafe.tmp")), "x").unwrap();
        fs::write(d.join("chats/damaged/bad.json"), "x").unwrap();
        fs::write(d.join("chats/notes.txt"), "x").unwrap();
        fs::write(d.join("skills/g/s/SKILL.md"), "x").unwrap();
        fs::write(d.join("logs/observatory.log"), "x").unwrap();
        fs::write(d.join("settings.json"), "{}").unwrap();
        fs::write(d.join("observatory.lock"), "").unwrap();
        fs::write(d.join("plugins.key"), [1; 32]).unwrap();
        fs::write(d.join("credentials.json"), "{\"token\":1}").unwrap();
        let c = collect(d).unwrap();
        let rels: Vec<&str> = c.files.iter().map(|f| f.rel.as_str()).collect();
        assert_eq!(
            rels,
            [
                format!("chats/{ID}.json").as_str(),
                "chats/damaged/bad.json",
                "settings.json",
                "skills/g/s/SKILL.md"
            ]
        );
        assert!(c.skipped.iter().any(|(r, _)| r == "chats/notes.txt"));
        for ex in [
            "credentials.json",
            "logs",
            "exports",
            "observatory.lock",
            "downloads",
            "plugins.key",
        ] {
            assert!(c.excluded.iter().any(|e| e == ex), "{ex}");
        }
    }
}
