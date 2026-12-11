//! Bounded workspace context. Each snapshot rechecks the file handles and only reparses
//! changed files. A run keeps its prompt snapshot while the cache tracks later edits.

use super::{effort::Effort, tools};
use observatory_ollama::CancelToken;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

mod retrieval;
pub(crate) use retrieval::{EMBEDDING_KEY, Query, embedding_setting, workspace_prompt};

const MAX_WORKSPACES: usize = 8;
const MAX_INDEX_BYTES: usize = 8 * 1024 * 1024;

pub(crate) struct Cache {
    workspaces: Mutex<HashMap<String, Workspace>>,
    embedding_dir: PathBuf,
    embedding_io: Mutex<()>,
}

#[derive(Default)]
struct Workspace {
    files: BTreeMap<PathBuf, Arc<Source>>,
}

pub(super) struct Source {
    path: PathBuf,
    label: String,
    modified: Option<SystemTime>,
    bytes: u64,
    indexed: bool,
    chunks: Vec<retrieval::Chunk>,
    symbols: Vec<String>,
}

impl Cache {
    pub(crate) fn new(embedding_dir: PathBuf) -> Self {
        Self {
            workspaces: Mutex::default(),
            embedding_dir,
            embedding_io: Mutex::default(),
        }
    }

    pub(crate) fn invalidate(&self, paths: &[&str]) {
        let mut workspaces = self.workspaces.lock().unwrap_or_else(|e| e.into_inner());
        for workspace in workspaces.values_mut() {
            workspace.files.retain(|file, _| {
                !paths
                    .iter()
                    .any(|path| super::policy::is_within(file, Path::new(path)))
            });
        }
    }

    pub(super) fn snapshot(&self, root: &str, cancel: &CancelToken) -> Vec<Arc<Source>> {
        let mut workspaces = self.workspaces.lock().unwrap_or_else(|e| e.into_inner());
        if workspaces.len() >= MAX_WORKSPACES && !workspaces.contains_key(root) {
            workspaces.clear();
        }
        let workspace = workspaces.entry(root.to_owned()).or_default();
        let root = Path::new(root);
        let mut files = BTreeMap::new();
        let mut indexed_bytes = 0;
        for path in tools::context_files(root, cancel) {
            let Some(mut file) = tools::open_context_file(root, &path) else {
                continue;
            };
            let modified = file.file.metadata().and_then(|meta| meta.modified()).ok();
            let label = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let bytes = file.size;
            let can_read = indexed_bytes + bytes as usize <= MAX_INDEX_BYTES;
            let existing = workspace.files.get(&path).filter(|old| {
                modified.is_some()
                    && old.modified == modified
                    && old.bytes == bytes
                    && old.indexed
                    && can_read
            });
            let source = existing.cloned().unwrap_or_else(|| {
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
                    indexed: text.is_some(),
                    chunks,
                    symbols,
                })
            });
            if source.indexed {
                indexed_bytes += bytes as usize;
            }
            files.insert(path, source);
        }
        workspace.files = files;
        workspace.files.values().cloned().collect()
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
}
