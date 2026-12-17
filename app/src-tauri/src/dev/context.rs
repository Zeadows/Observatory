//! Bounded workspace context. Each snapshot rechecks the file handles and only reparses
//! changed files. A run keeps its prompt snapshot while the cache tracks later edits.

use super::{effort::Effort, tools};
use observatory_ollama::CancelToken;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

mod retrieval;
pub(crate) use retrieval::{
    EMBEDDING_CPU_KEY, EMBEDDING_KEY, Query, embedding_setting, workspace_prompt,
};

const MAX_WORKSPACES: usize = 8;

/// A vector file's name: 64 lower-case hex digits, then `.json`.
/// F11: an ordinary file's size and last change time (nanoseconds), never through a link.
fn file_identity(path: &Path) -> Option<(u64, u128)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || crate::win_fs::is_link(&meta) {
        return None;
    }
    let at = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some((meta.len(), at))
}

pub(crate) fn is_vector_file_name(name: &str) -> bool {
    name.strip_suffix(".json").is_some_and(|stem| {
        stem.len() == 64 && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}
const MAX_INDEX_BYTES: usize = 8 * 1024 * 1024;

/// The vector files (name, bytes), and why the list may be incomplete.
pub(crate) type VectorScan = (Vec<(String, u64)>, Option<String>);

pub(crate) struct Cache {
    workspaces: Mutex<HashMap<String, Workspace>>,
    /// Bumped by every [`Cache::invalidate`], so a walk that overlapped an edit does not
    /// write its possibly stale entries back.
    generation: AtomicU64,
    embedding_dir: PathBuf,
    embedding_io: Mutex<()>,
    /// Per chat: the cached model list, a pause after an embedding failure and which notes
    /// were already shown.
    chats: Mutex<HashMap<String, retrieval::ChatState>>,
}

#[derive(Default)]
struct Workspace {
    files: BTreeMap<PathBuf, Arc<Source>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Indexed {
    /// Read, split into chunks and searched.
    Text,
    /// Read once and found to be binary or not decodable text: kept by size and modified
    /// time so it is not read again every turn.
    NotText,
    /// Left out (the index budget was full); never read.
    OverBudget,
}

pub(super) struct Source {
    path: PathBuf,
    label: String,
    modified: Option<SystemTime>,
    bytes: u64,
    indexed: Indexed,
    chunks: Vec<retrieval::Chunk>,
    symbols: Vec<String>,
}

/// One workspace's files as seen now. `partial` when the walk stopped at its entry or time
/// limit (or was cancelled) before it saw every file.
pub(super) struct Snapshot {
    pub files: Vec<Arc<Source>>,
    pub partial: bool,
}

impl Cache {
    pub(crate) fn new(embedding_dir: PathBuf) -> Self {
        Self {
            workspaces: Mutex::default(),
            generation: AtomicU64::new(0),
            embedding_dir,
            embedding_io: Mutex::default(),
            chats: Mutex::default(),
        }
    }

    /// M3: the vector files (name, bytes), for Settings › Data. Only names this build writes.
    /// H10: `Err` when the folder can't be listed or isn't an ordinary folder in the data
    /// folder; `.1` says when some entries couldn't be read (the list may be incomplete).
    pub(crate) fn scan_vector_files(&self) -> Result<VectorScan, String> {
        let _io = self.embedding_io.lock().unwrap_or_else(|e| e.into_inner());
        if !crate::dev::checkpoints::check_store_dir(&self.embedding_dir, "search vectors")? {
            return Ok((Vec::new(), None));
        }
        let entries = std::fs::read_dir(&self.embedding_dir).map_err(|e| {
            format!(
                "Observatory couldn’t list its search vectors ({e}), so their size isn’t known. Nothing was deleted."
            )
        })?;
        let mut skipped = 0u64;
        let mut out: Vec<(String, u64)> = Vec::new();
        for e in entries {
            let Ok(e) = e else {
                skipped += 1;
                continue;
            };
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            if !is_vector_file_name(&name) {
                continue;
            }
            match std::fs::symlink_metadata(e.path()) {
                Ok(meta) if meta.is_file() && !crate::win_fs::is_link(&meta) => {
                    out.push((name, meta.len()));
                }
                _ => skipped += 1,
            }
        }
        out.sort();
        let problem = (skipped > 0).then(|| {
            format!(
                "{skipped} search vector {} couldn’t be read or {} a link, so this list may be incomplete. Links are never followed or deleted.",
                if skipped == 1 { "file" } else { "files" },
                if skipped == 1 { "is" } else { "are" },
            )
        });
        Ok((out, problem))
    }

    /// The vector files that could be listed (none when the folder can't be).
    #[cfg(test)]
    pub(crate) fn vector_files(&self) -> Vec<(String, u64)> {
        self.scan_vector_files().map(|(f, _)| f).unwrap_or_default()
    }

    /// M3: the vector file name of a workspace folder.
    pub(crate) fn vector_file_for(root: &str) -> String {
        retrieval::vector_file_name(root)
    }

    /// The vectors folder (`<data>/workspace-embeddings`).
    pub(crate) fn vector_dir(&self) -> &std::path::Path {
        &self.embedding_dir
    }

    /// F11: a vector file's identity (size and last change), read without following a link.
    /// `None` when it isn't an ordinary file there.
    pub(crate) fn vector_identity(&self, name: &str) -> Option<(u64, u128)> {
        if !is_vector_file_name(name) {
            return None;
        }
        let _io = self.embedding_io.lock().unwrap_or_else(|e| e.into_inner());
        file_identity(&self.embedding_dir.join(name))
    }

    /// M3: deletes one vector file (they are rebuilt from the files when needed). Returns its
    /// size; `Ok(None)` when it was already gone (a removed empty file is `Some(0)`). H10:
    /// refused when the folder isn't an ordinary folder in the data folder. F11: with
    /// `expected`, refused when the file was replaced or rewritten since (a different size or
    /// time), so the confirmation only ever covers the bytes it was about.
    pub(crate) fn remove_vector_file(
        &self,
        name: &str,
        expected: Option<(u64, u128)>,
    ) -> Result<Option<u64>, String> {
        if !is_vector_file_name(name) {
            return Err("That isn't a search vector file.".to_owned());
        }
        use crate::dev::checkpoints::{StoreDir, inspect_store_dir};
        let _io = self.embedding_io.lock().unwrap_or_else(|e| e.into_inner());
        let store = || match inspect_store_dir(&self.embedding_dir, "search vectors")? {
            StoreDir::Missing => Ok(None),
            StoreDir::Ordinary(real) => Ok(Some(real)),
            StoreDir::Linked(_, problem) => Err(problem),
        };
        let Some(real_store) = store()? else {
            return Ok(None);
        };
        let path = self.embedding_dir.join(name);
        let bytes = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() && !crate::win_fs::is_link(&meta) => meta.len(),
            Ok(_) => return Err("That isn't a search vector file.".to_owned()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("Could not delete the search vectors: {e}")),
        };
        // Review 2026-12-17: checked again immediately before the delete, so a link swapped
        // in since is caught: the same ordinary folder, and the file really in it.
        let moved = || {
            "The search vectors folder changed while it was being cleaned up, so nothing was deleted."
                .to_owned()
        };
        if store()?.as_ref() != Some(&real_store)
            || !std::fs::canonicalize(&path).is_ok_and(|p| p.parent() == Some(real_store.as_path()))
        {
            return Err(moved());
        }
        if expected.is_some_and(|was| file_identity(&path) != Some(was)) {
            return Err(
                "Those search vectors were saved again while you were deciding, so they were kept. Open the list again to check."
                    .to_owned(),
            );
        }
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("Could not delete the search vectors: {e}")),
        }
    }

    pub(crate) fn invalidate(&self, paths: &[&str]) {
        let mut workspaces = self.workspaces.lock().unwrap_or_else(|e| e.into_inner());
        self.generation.fetch_add(1, Ordering::SeqCst);
        for workspace in workspaces.values_mut() {
            workspace.files.retain(|file, _| {
                !paths
                    .iter()
                    .any(|path| super::policy::is_within(file, Path::new(path)))
            });
        }
    }

    /// Walks `root` without holding the cache lock: copy the cached entries, walk and read
    /// only what changed, then merge. A complete walk replaces the cached set (dropping
    /// deleted files). A partial one only adds to it, so a cut-short walk never shrinks it.
    pub(super) fn snapshot(&self, root: &str, cancel: &CancelToken) -> Snapshot {
        let (previous, generation) = {
            let mut workspaces = self.workspaces.lock().unwrap_or_else(|e| e.into_inner());
            if workspaces.len() >= MAX_WORKSPACES && !workspaces.contains_key(root) {
                workspaces.clear();
            }
            let files = workspaces
                .get(root)
                .map(|workspace| workspace.files.clone())
                .unwrap_or_default();
            (files, self.generation.load(Ordering::SeqCst))
        };
        let key = root;
        let root = Path::new(root);
        let mut files = BTreeMap::new();
        let mut indexed_bytes = 0;
        let complete = tools::context_files(root, cancel, |path| {
            let Some(mut file) = tools::open_context_file(root, &path) else {
                return;
            };
            let modified = file.file.metadata().and_then(|meta| meta.modified()).ok();
            let bytes = file.size;
            let can_read = indexed_bytes + bytes as usize <= MAX_INDEX_BYTES;
            let existing = previous.get(&path).filter(|old| {
                modified.is_some()
                    && old.modified == modified
                    && old.bytes == bytes
                    && match old.indexed {
                        Indexed::Text => can_read,
                        Indexed::NotText => true,
                        Indexed::OverBudget => !can_read,
                    }
            });
            let source = existing.cloned().unwrap_or_else(|| {
                let label = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let text = can_read.then(|| tools::context_text(&mut file)).flatten();
                let symbols = text
                    .as_deref()
                    .map_or_else(Vec::new, |text| symbols(&path, text));
                let chunks = text
                    .as_deref()
                    .map_or_else(Vec::new, |text| retrieval::chunks(&label, text));
                Arc::new(Source {
                    path: path.clone(),
                    label,
                    modified,
                    bytes,
                    indexed: match (can_read, text.is_some()) {
                        (_, true) => Indexed::Text,
                        (true, false) => Indexed::NotText,
                        (false, false) => Indexed::OverBudget,
                    },
                    chunks,
                    symbols,
                })
            });
            if source.indexed == Indexed::Text {
                indexed_bytes += bytes as usize;
            }
            files.insert(path, source);
        });
        {
            let mut workspaces = self.workspaces.lock().unwrap_or_else(|e| e.into_inner());
            if self.generation.load(Ordering::SeqCst) == generation {
                if workspaces.len() >= MAX_WORKSPACES && !workspaces.contains_key(key) {
                    workspaces.clear();
                }
                let workspace = workspaces.entry(key.to_owned()).or_default();
                if complete {
                    workspace.files.clone_from(&files);
                } else {
                    workspace.files.extend(files.clone());
                }
            }
        }
        Snapshot {
            files: files.into_values().collect(),
            partial: !complete,
        }
    }

    #[cfg(test)]
    fn cached_files(&self, root: &str) -> usize {
        let workspaces = self.workspaces.lock().unwrap_or_else(|e| e.into_inner());
        workspaces
            .get(root)
            .map_or(0, |workspace| workspace.files.len())
    }

    #[cfg(test)]
    fn is_cached(&self, root: &str, path: &Path) -> bool {
        let workspaces = self.workspaces.lock().unwrap_or_else(|e| e.into_inner());
        workspaces
            .get(root)
            .is_some_and(|workspace| workspace.files.contains_key(path))
    }
}

pub(super) fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.len() >= 2)
        .map(str::to_lowercase)
        .collect()
}

fn symbols(path: &Path, text: &str) -> Vec<String> {
    let declarations: &[&str] = match path.extension().and_then(|ext| ext.to_str()) {
        Some("rs") => &["fn", "struct", "enum", "trait", "type", "union", "mod"],
        Some("py" | "pyi") => &["def", "class"],
        Some("js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx") => &[
            "function",
            "class",
            "interface",
            "type",
            "enum",
            "namespace",
        ],
        _ => &[
            "func",
            "fn",
            "function",
            "def",
            "class",
            "struct",
            "interface",
            "type",
        ],
    };
    let mut found = Vec::new();
    for line in text.lines() {
        let mut trimmed = line.trim_start();
        if let Some(rest) = trimmed
            .strip_prefix("pub(")
            .and_then(|line| line.split_once(')'))
        {
            trimmed = rest.1;
        }
        let mut tokens = trimmed
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .filter(|token| !token.is_empty());
        if !trimmed
            .trim_start()
            .starts_with(|c: char| c.is_alphabetic())
        {
            continue;
        }
        let arrow = trimmed.contains("=>") && trimmed.contains('=');
        let kind = tokens.find(|word| {
            !matches!(
                *word,
                "pub"
                    | "export"
                    | "default"
                    | "async"
                    | "unsafe"
                    | "abstract"
                    | "declare"
                    | "local"
            ) && (*word != "const" || arrow)
        });
        let declaration = kind.is_some_and(|kind| declarations.contains(&kind));
        let arrow = arrow && matches!(kind, Some("const" | "let" | "var"));
        if (declaration || arrow)
            && let Some(name) = tokens.next()
            && name.chars().count() <= 80
            && !found.iter().any(|symbol| symbol == name)
        {
            found.push(name.to_owned());
            if found.len() == 12 {
                break;
            }
        }
    }
    found
}

pub(crate) fn budget(effort: Effort, context_limit: Option<u64>, history_chars: usize) -> usize {
    let requested = match effort {
        Effort::Low => 700,
        Effort::Medium => 1700,
        Effort::High => 3400,
    };
    // Conservative character allowance, leaving room for tool calls and the reply.
    let window = context_limit.unwrap_or(8192).saturating_mul(3) as usize;
    requested.min(window.saturating_sub(history_chars + window / 3) / 4)
}

/// The text of the per-turn workspace context message, or None when nothing was selected.
pub(crate) fn context_text(map: &str, excerpts: &str) -> Option<String> {
    let parts: Vec<_> = [
        ("Repository map", map),
        ("Relevant workspace excerpts", excerpts),
    ]
    .into_iter()
    .filter(|(_, text)| !text.is_empty())
    .map(|(label, text)| format!("{label}:\n{text}"))
    .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

pub(super) fn repository_map(
    files: &[Arc<Source>],
    query: &str,
    budget: usize,
    qualified: bool,
) -> String {
    let query = words(query);
    let mut ranked: Vec<_> = files
        .iter()
        .map(|source| {
            let mut terms = words(&source.label);
            terms.extend(source.symbols.iter().flat_map(|name| words(name)));
            (terms.intersection(&query).count(), source)
        })
        .collect();
    ranked.sort_by_key(|(score, source)| {
        (
            std::cmp::Reverse(*score),
            source.label.matches('/').count(),
            &source.label,
        )
    });
    let mut map = String::new();
    for (_, source) in ranked {
        let path = if qualified {
            source.path.to_string_lossy().into_owned()
        } else {
            source.label.clone()
        };
        let row = if source.symbols.is_empty() {
            format!("{path}\n")
        } else {
            format!("{path}: {}\n", source.symbols.join(", "))
        };
        if map.len() + row.len() <= budget {
            map.push_str(&row);
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_common_declarations_and_skips_comments() {
        for (file, code, expected) in [
            (
                "lib.rs",
                "// fn hidden() {}\npub(crate) async fn run() {}\npub struct Job;",
                vec!["run", "Job"],
            ),
            (
                "main.py",
                "# class Hidden\nasync def run():\nclass Job:",
                vec!["run", "Job"],
            ),
            (
                "main.ts",
                "export default class Job {}\nexport async function run() {}",
                vec!["Job", "run"],
            ),
            (
                "main.go",
                "func main() {}\ntype Job struct {}",
                vec!["main", "Job"],
            ),
        ] {
            assert_eq!(symbols(Path::new(file), code), expected);
        }
    }

    /// H5: a binary file is read once and then kept by size and modified time, so it is not
    /// read again on every turn; an unchanged text file is reused too.
    #[test]
    fn unchanged_binary_and_text_files_are_not_read_again() {
        use crate::test_support::TempDir;
        let root = TempDir::in_workspace();
        std::fs::write(root.0.join("blob.bin"), [0u8, 1, 2, 3, 0, 9]).unwrap();
        std::fs::write(root.0.join("lib.rs"), "pub fn owl() {}").unwrap();
        let data = TempDir::new();
        let cache = Cache::new(data.0.clone());
        let key = root.0.to_string_lossy().into_owned();
        let cancel = CancelToken::new();
        let first = cache.snapshot(&key, &cancel);
        let second = cache.snapshot(&key, &cancel);
        assert!(!first.partial);
        assert_eq!(first.files.len(), 2);
        for (a, b) in first.files.iter().zip(&second.files) {
            assert!(Arc::ptr_eq(a, b), "{} was rebuilt", a.label);
        }
        let blob = first.files.iter().find(|f| f.label == "blob.bin").unwrap();
        assert!(blob.indexed == Indexed::NotText);
        assert!(blob.chunks.is_empty());
    }
}
