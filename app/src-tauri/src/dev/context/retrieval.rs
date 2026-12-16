//! Local retrieval over the checked workspace snapshot. The in-memory keyword index
//! has no database dependency. A reranker can be added between rank() and prompt selection.

use super::{Cache, MAX_WORKSPACES, Source, repository_map, words};
use crate::chat::service::js_len;
use crate::dev::tools::js_slice;
use observatory_chats::{JsonValue, Settings, write_atomic};
use observatory_ollama::{CancelToken, ModelSummary, OllamaClient};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(crate) const EMBEDDING_KEY: &str = "workspaceEmbeddingModel";
pub(crate) const EMBEDDING_CPU_KEY: &str = "workspaceEmbeddingCpu";
const DEFAULT_MODEL: &str = "nomic-embed-text";
const VERSION: u32 = 2;
const MAX_CACHED_VECTORS: usize = 256;
const MAX_CACHE_BYTES: u64 = 16 * 1024 * 1024;
const CHUNK_CHARS: usize = 980;
const MAX_CHUNKS_PER_FILE: usize = 64;
/// The cosine similarity from which an embedding match counts.
const SEMANTIC_MIN: f32 = 0.45;

pub(crate) fn embedding_setting(settings: &Settings) -> &str {
    settings
        .get(EMBEDDING_KEY)
        .and_then(JsonValue::as_str)
        .unwrap_or_default()
}

pub(super) struct Chunk {
    key: String,
    line: usize,
    last_line: usize,
    text: String,
    terms: HashSet<String>,
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|n| format!("{n:02x}"))
        .collect()
}

pub(super) fn chunks(path: &str, text: &str) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    let mut buf = String::new();
    let mut start = 1;
    let mut end = 1;
    let mut flush = |buf: &mut String, line, last_line| {
        let text = std::mem::take(buf);
        if !text.trim().is_empty() {
            let key = hash(format!("{path}\0{line}\0{text}").as_bytes());
            let terms = words(&text);
            chunks.push(Chunk {
                key,
                line,
                last_line,
                text,
                terms,
            });
        }
        chunks.len() >= MAX_CHUNKS_PER_FILE
    };
    'file: for (line, text) in text.lines().enumerate() {
        let line = line + 1;
        // Split even a single long line without cutting a UTF-8 codepoint.
        let mut rest = text;
        loop {
            let mut split = rest.len().min(CHUNK_CHARS - 1);
            while !rest.is_char_boundary(split) {
                split -= 1;
            }
            if buf.len() + split >= CHUNK_CHARS && flush(&mut buf, start, end) {
                break 'file;
            }
            if buf.is_empty() {
                start = line;
            }
            buf.push_str(&rest[..split]);
            buf.push('\n');
            end = line;
            rest = &rest[split..];
            if rest.is_empty() {
                break;
            }
        }
    }
    flush(&mut buf, start, end);
    chunks
}

struct Match<'a> {
    index: usize,
    workspace: usize,
    file: &'a Source,
    chunk: &'a Chunk,
    keyword: usize,
    semantic: Option<f32>,
}

fn keyword<'a>(query: &str, files: &[(&'a Source, usize)]) -> Vec<Match<'a>> {
    let mut terms = words(query);
    for stop in [
        "the", "and", "for", "you", "with", "should", "this", "it", "to", "in", "of", "a", "an",
        "is", "as", "by", "on", "be", "are", "file", "files", "use", "add", "fix", "change",
        "update", "from", "that", "when", "test", "tests",
    ] {
        terms.remove(stop);
    }
    let mut document_frequency = BTreeMap::<&str, usize>::new();
    for (file, _) in files {
        for chunk in &file.chunks {
            for term in terms.intersection(&chunk.terms) {
                *document_frequency.entry(term).or_default() += 1;
            }
        }
    }
    let weight = |term: &str| 1 + 32 / (1 + document_frequency.get(term).copied().unwrap_or(0));
    let mut matches = Vec::new();
    for &(file, workspace) in files {
        let path = words(&file.label);
        let path_weight = terms
            .intersection(&path)
            .map(|t| weight(t) * 2)
            .sum::<usize>();
        for chunk in &file.chunks {
            let score = path_weight
                + terms
                    .intersection(&chunk.terms)
                    .map(|t| weight(t))
                    .sum::<usize>();
            matches.push(Match {
                index: matches.len(),
                workspace,
                file,
                chunk,
                keyword: score,
                semantic: None,
            });
        }
    }
    matches.sort_by_key(|m| std::cmp::Reverse(m.keyword));
    matches
}

fn rank(matches: &mut Vec<Match<'_>>) {
    // Give both channels a vote without assuming keyword counts and cosine similarities
    // are comparable measurements. Ignore weak semantic-only matches.
    let mut semantic: Vec<_> = matches
        .iter()
        .filter_map(|m| {
            m.semantic
                .filter(|s| *s >= SEMANTIC_MIN)
                .map(|score| (m.index, score))
        })
        .collect();
    semantic.sort_by(|a, b| b.1.total_cmp(&a.1));
    let semantic: BTreeMap<_, _> = semantic
        .into_iter()
        .enumerate()
        .map(|(i, (index, _))| (index, i))
        .collect();
    let lexical: BTreeMap<_, _> = matches
        .iter()
        .filter(|m| m.keyword > 0)
        .enumerate()
        .map(|(i, m)| (m.index, i))
        .collect();
    let score = |m: &Match<'_>| {
        lexical.get(&m.index).map_or(0, |i| 6000 / (12 + i))
            + semantic.get(&m.index).map_or(0, |i| 5000 / (12 + i))
    };
    matches.retain(|m| score(m) > 0);
    matches.sort_by_key(|m| std::cmp::Reverse(score(m)));
}

fn cosine(a: &[f32], b: &[f32]) -> Option<f32> {
    if a.len() != b.len() {
        return None;
    }
    let (dot, aa, bb) = a
        .iter()
        .zip(b)
        .fold((0f64, 0f64, 0f64), |(dot, aa, bb), (&a, &b)| {
            let (a, b) = (f64::from(a), f64::from(b));
            (dot + a * b, aa + a * a, bb + b * b)
        });
    (aa > 0.0 && bb > 0.0)
        .then(|| (dot / (aa * bb).sqrt()) as f32)
        .filter(|s| s.is_finite())
}

#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    model: String,
    /// Bumped on each save. Every vector keeps the tick it was last useful at, so the cap
    /// evicts the least recently used ones first.
    clock: u64,
    vectors: BTreeMap<String, StoredVector>,
}

#[derive(Serialize, Deserialize)]
struct StoredVector {
    used: u64,
    values: Vec<f32>,
}

impl Stored {
    fn load(path: &Path, model: &str) -> Self {
        let loaded: Option<Self> = crate::dev::policy::open_exact(path).ok().and_then(|file| {
            if file.dir || file.links != 1 || file.size > MAX_CACHE_BYTES {
                return None;
            }
            serde_json::from_reader(BufReader::new(file.file.take(MAX_CACHE_BYTES))).ok()
        });
        loaded
            .filter(|store| store.version == VERSION && store.model == model)
            .unwrap_or_else(|| Self {
                version: VERSION,
                model: model.to_owned(),
                clock: 0,
                vectors: BTreeMap::new(),
            })
    }

    fn vector(&self, key: &str) -> Option<&[f32]> {
        self.vectors.get(key).map(|stored| stored.values.as_slice())
    }

    /// Marks `touched` as used now, makes room for `new` by evicting the least recently
    /// used vectors (oldest tick first, then by key so the choice is stable), then adds `new`.
    fn update(&mut self, touched: &HashSet<String>, new: Vec<(String, Vec<f32>)>) {
        self.clock += 1;
        let now = self.clock;
        for key in touched {
            if let Some(stored) = self.vectors.get_mut(key) {
                stored.used = now;
            }
        }
        let over = (self.vectors.len() + new.len()).saturating_sub(MAX_CACHED_VECTORS);
        if over > 0 {
            let mut by_age: Vec<_> = self
                .vectors
                .iter()
                .map(|(key, stored)| (stored.used, key.clone()))
                .collect();
            by_age.sort();
            for (_, key) in by_age.into_iter().take(over) {
                self.vectors.remove(&key);
            }
        }
        for (key, values) in new.into_iter().take(MAX_CACHED_VECTORS) {
            self.vectors.insert(key, StoredVector { used: now, values });
        }
    }
}

fn cache_path(cache: &Cache, root: &str) -> PathBuf {
    cache.embedding_dir.join(vector_file_name(root))
}

/// M3: the vector file of the workspace folder `root` (named by its hash; the folder itself is
/// not written in the file).
pub(super) fn vector_file_name(root: &str) -> String {
    format!("{}.json", hash(root.as_bytes()))
}

/// Per chat: the local model list (asked once per [`MODELS_FRESH`]), a pause after an
/// embedding failure, and which one-line notes the chat has already shown.
#[derive(Default)]
pub(in crate::dev) struct ChatState {
    models: Option<(Instant, Vec<ModelSummary>)>,
    paused_until: Option<Instant>,
    noted_semantic: bool,
    noted_partial: bool,
}

const MAX_CHATS: usize = 64;
const MODELS_FRESH: Duration = Duration::from_secs(5 * 60);
/// After a failed or missing embedding model, keyword search alone for this long, instead of
/// paying the model list and the embedding timeout on every turn.
const PAUSE_AFTER_FAILURE: Duration = Duration::from_secs(5 * 60);

fn with_chat<T>(cache: &Cache, chat: &str, f: impl FnOnce(&mut ChatState) -> T) -> T {
    let mut chats = cache.chats.lock().unwrap_or_else(|e| e.into_inner());
    if chats.len() >= MAX_CHATS && !chats.contains_key(chat) {
        chats.clear();
    }
    f(chats.entry(chat.to_owned()).or_default())
}

/// Why embedding search was not used. `unavailable` is false when the owner turned it off.
struct NotUsed {
    note: &'static str,
    unavailable: bool,
}

impl NotUsed {
    const fn unavailable(note: &'static str) -> Self {
        Self {
            note,
            unavailable: true,
        }
    }
}

/// True when the setting turns embedding search off (any letter case).
fn is_off(setting: &str) -> bool {
    setting.trim().eq_ignore_ascii_case("off")
}

#[allow(clippy::too_many_arguments)]
fn add_semantic(
    cache: &Cache,
    client: &OllamaClient,
    chat: &str,
    folders: &[String],
    matches: &mut [Match<'_>],
    query: &str,
    setting: &str,
    cpu_only: bool,
    complete: &[bool],
    cancel: &CancelToken,
) -> Result<String, NotUsed> {
    if is_off(setting) {
        return Err(NotUsed {
            note: "Embedding search is off. Used keyword search.",
            unavailable: false,
        });
    }
    let setting = setting.trim();
    if crate::local_ai::names::is_cloud(setting) {
        return Err(NotUsed::unavailable(
            "A cloud embedding model is never used. Used keyword search.",
        ));
    }
    let name = if setting.is_empty() {
        DEFAULT_MODEL
    } else {
        setting
    };
    let now = Instant::now();
    let pause = |cache: &Cache| {
        if !cancel.is_cancelled() {
            with_chat(cache, chat, |state| {
                state.paused_until = Some(Instant::now() + PAUSE_AFTER_FAILURE);
            });
        }
    };
    let cached_models = with_chat(cache, chat, |state| {
        if state.paused_until.is_some_and(|until| until > now) {
            return Err(NotUsed::unavailable(
                "Embedding search is paused for a few minutes after it failed. Used keyword search.",
            ));
        }
        Ok(state
            .models
            .as_ref()
            .filter(|(at, _)| now.duration_since(*at) < MODELS_FRESH)
            .map(|(_, models)| models.clone()))
    })?;
    let models = match cached_models {
        Some(models) => models,
        None => {
            let listed = client
                .clone()
                // Generous: a busy Ollama (loading a model) can be slow here, and a failure
                // pauses embedding search for minutes. The list is cached per chat.
                .with_timeout(Duration::from_secs(5))
                .list_models()
                .map_err(|_| {
                    pause(cache);
                    NotUsed::unavailable(
                        "Could not list local embedding models. Used keyword search.",
                    )
                })?;
            with_chat(cache, chat, |state| {
                state.models = Some((Instant::now(), listed.clone()));
            });
            listed
        }
    };
    let model = models
        .into_iter()
        .filter(|m| !crate::local_ai::names::is_cloud(&m.name))
        .find(|m| {
            m.name == name
                || m.name.strip_suffix(":latest") == Some(name)
                || (setting.is_empty()
                    && m.name.split_once(':').is_some_and(|(stem, _)| stem == name))
        })
        .ok_or_else(|| {
            pause(cache);
            NotUsed::unavailable("The embedding model is not installed. Used keyword search.")
        })?;
    let identity = model
        .digest
        .as_ref()
        .map(|digest| format!("{}:{digest}", model.name));
    let paths: Vec<_> = folders.iter().map(|root| cache_path(cache, root)).collect();
    let cached = {
        let _io = cache.embedding_io.lock().unwrap_or_else(|e| e.into_inner());
        paths
            .iter()
            .map(|path| identity.as_ref().map(|id| Stored::load(path, id)))
            .collect::<Vec<_>>()
    };
    // Search stored vectors for the entire current snapshot. Fill a bounded batch with
    // keyword candidates and one chunk per file so semantic-only matches can surface.
    let mut missing = Vec::new();
    let mut sampled = HashSet::new();
    for (i, m) in matches.iter().enumerate() {
        if missing.len() >= 24 {
            break;
        }
        if cached[m.workspace]
            .as_ref()
            .is_some_and(|store| store.vectors.contains_key(&m.chunk.key))
        {
            continue;
        }
        if missing.len() < 8 || sampled.insert(&m.file.path) {
            sampled.insert(&m.file.path);
            missing.push(i);
        }
    }
    let nomic = model.name.starts_with("nomic-embed-text");
    let mut inputs = vec![format!(
        "{}{}",
        if nomic { "search_query: " } else { "" },
        js_slice(query, 2000)
    )];
    inputs.extend(missing.iter().map(|&i| {
        let m = &matches[i];
        format!(
            "{}{}\n{}",
            if nomic { "search_document: " } else { "" },
            m.file.label,
            m.chunk.text
        )
    }));
    let mut vectors = client
        .clone()
        .with_timeout(Duration::from_secs(15))
        .embed(&model.name, &inputs, cpu_only, cancel)
        .map_err(|_| {
            pause(cache);
            NotUsed::unavailable("The local embedding request failed. Used keyword search.")
        })?
        .into_iter();
    let query_vector = vectors.next().ok_or_else(|| {
        pause(cache);
        NotUsed::unavailable("Ollama returned no query embedding. Used keyword search.")
    })?;
    let mut touched = vec![HashSet::new(); paths.len()];
    for m in matches.iter_mut() {
        m.semantic = cached[m.workspace]
            .as_ref()
            .and_then(|store| store.vector(&m.chunk.key))
            .and_then(|vector| cosine(&query_vector, vector));
        if m.semantic.is_some_and(|s| s >= SEMANTIC_MIN) {
            touched[m.workspace].insert(m.chunk.key.clone());
        }
    }
    let mut additions = vec![Vec::new(); paths.len()];
    for (i, vector) in missing.into_iter().zip(vectors) {
        let m = &mut matches[i];
        m.semantic = cosine(&query_vector, &vector);
        additions[m.workspace].push((m.chunk.key.clone(), vector));
    }
    if let Some(identity) = identity {
        let _io = cache.embedding_io.lock().unwrap_or_else(|e| e.into_inner());
        if std::fs::create_dir_all(&cache.embedding_dir).is_ok()
            && crate::dev::policy::open_exact(&cache.embedding_dir).is_ok_and(|dir| dir.dir)
        {
            for (workspace, ((path, new), touched)) in
                paths.iter().zip(additions).zip(touched).enumerate()
            {
                let mut store = Stored::load(path, &identity);
                // Vectors of chunks that no longer exist go, but only when this walk saw the
                // whole folder: a partial walk keeps what it did not reach.
                if complete.get(workspace).copied().unwrap_or(false) {
                    let current: HashSet<_> = matches
                        .iter()
                        .filter(|m| m.workspace == workspace)
                        .map(|m| m.chunk.key.as_str())
                        .collect();
                    store
                        .vectors
                        .retain(|key, _| current.contains(key.as_str()));
                }
                store.update(&touched, new);
                if let Ok(bytes) = serde_json::to_vec(&store)
                    && bytes.len() as u64 <= MAX_CACHE_BYTES
                {
                    let _ = write_atomic(path, &bytes);
                }
            }
        }
    }
    Ok(format!(
        "Used keyword search and local embeddings from {}.",
        model.name
    ))
}

pub(crate) struct Prompt {
    pub map: String,
    pub excerpts: String,
    pub record: Value,
    /// A plain one-line note for the chat itself, at most once per chat for each reason:
    /// embedding search is unavailable, or the folder is too large to map completely.
    pub chat_note: Option<String>,
}

pub(crate) struct Query<'a> {
    /// The chat, for its model list, failure pause and notes already shown.
    pub chat: &'a str,
    pub text: &'a str,
    pub allowance: usize,
    pub model: &'a str,
    pub cpu_only: bool,
}

pub(crate) fn workspace_prompt(
    cache: &Cache,
    client: &OllamaClient,
    folders: &[String],
    query: Query<'_>,
    cancel: &CancelToken,
    allowed: impl FnOnce() -> bool,
) -> Prompt {
    let Query {
        chat,
        text: query,
        allowance,
        model,
        cpu_only,
    } = query;
    let empty = |note: &str| Prompt {
        map: String::new(),
        excerpts: String::new(),
        record: json!({"note": note, "budget": allowance}),
        chat_note: None,
    };
    if allowance < 100 {
        return empty("There was too little room for workspace context.");
    }
    let folders = &folders[..folders.len().min(MAX_WORKSPACES)];
    let snapshots: Vec<_> = folders
        .iter()
        .map(|root| cache.snapshot(root, cancel))
        .collect();
    if cancel.is_cancelled() || !allowed() {
        return empty(
            "Workspace context was skipped because the run stopped or read approval changed.",
        );
    }
    let partial = snapshots.iter().any(|snapshot| snapshot.partial);
    let complete: Vec<_> = snapshots.iter().map(|snapshot| !snapshot.partial).collect();
    let indexed: Vec<_> = snapshots
        .iter()
        .enumerate()
        .flat_map(|(workspace, snapshot)| {
            snapshot
                .files
                .iter()
                .map(move |file| (file.as_ref(), workspace))
        })
        .collect();
    let map = repository_map(
        &snapshots
            .iter()
            .flat_map(|snapshot| snapshot.files.iter().cloned())
            .collect::<Vec<_>>(),
        query,
        allowance / 2,
        folders.len() > 1,
    );
    let mut matches = keyword(query, &indexed);
    let mut unavailable = None;
    let mut note = if allowance < 400 {
        matches.clear();
        "There was too little room for workspace excerpts.".to_owned()
    } else if matches.is_empty() || query.trim().is_empty() || cancel.is_cancelled() {
        "No workspace text was available for retrieval.".to_owned()
    } else {
        add_semantic(
            cache,
            client,
            chat,
            folders,
            &mut matches,
            query,
            model,
            cpu_only,
            &complete,
            cancel,
        )
        .unwrap_or_else(|not_used| {
            if not_used.unavailable {
                unavailable = Some(not_used.note);
            }
            not_used.note.to_owned()
        })
    };
    if partial {
        note.push_str(PARTIAL_NOTE);
    }
    let chat_note = with_chat(cache, chat, |state| {
        let mut lines = Vec::new();
        if unavailable.is_some() && !state.noted_semantic {
            state.noted_semantic = true;
            lines.push(
                "Local embedding search is unavailable, so workspace context uses keyword \
                 search for now (details in What was sent).",
            );
        }
        if partial && !state.noted_partial {
            state.noted_partial = true;
            lines.push(
                "This workspace is too large to map in full, so workspace context covers \
                 only part of it.",
            );
        }
        (!lines.is_empty()).then(|| lines.join(" "))
    });
    rank(&mut matches);
    let mut excerpts = String::new();
    let mut selected = Vec::new();
    let mut per_file = BTreeMap::new();
    for m in matches {
        let count = per_file.entry(&m.file.path).or_insert(0);
        let path = if folders.len() > 1 {
            m.file.path.to_string_lossy()
        } else {
            m.file.label.as_str().into()
        };
        let header = format!("{path}:{}\n", m.chunk.line);
        let left = (allowance / 2).saturating_sub(excerpts.len() + header.len() + 2);
        if *count >= 2 || left < 100 {
            continue;
        }
        let mut end = m.chunk.text.len().min(left);
        while !m.chunk.text.is_char_boundary(end) {
            end -= 1;
        }
        let text = &m.chunk.text[..end];
        let last_line = m.chunk.line
            + text
                .trim_end_matches('\n')
                .bytes()
                .filter(|b| *b == b'\n')
                .count();
        excerpts.push_str(&header);
        excerpts.push_str(text);
        excerpts.push_str("\n\n");
        *count += 1;
        selected.push(json!({"path": path, "firstLine": m.chunk.line, "lastLine": last_line.min(m.chunk.last_line),
            "chars": js_len(text), "keywordMatch": m.keyword > 0, "embeddingMatch": m.semantic.is_some_and(|s| s >= SEMANTIC_MIN)}));
    }
    Prompt {
        record: json!({"note": note, "budget": allowance, "partial": partial, "filesMapped": map.lines().count(),
            "mapChars": js_len(&map), "excerptChars": js_len(&excerpts), "excerpts": selected}),
        map,
        excerpts,
        chat_note,
    }
}

const PARTIAL_NOTE: &str =
    " The folder walk stopped at its file or time limit, so only part of the workspace was mapped.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeOllama, TempDir, json_reply};
    use std::fs;

    #[test]
    fn keyword_retrieval_skips_noise_and_reindexes_tool_changes() {
        let root = TempDir::in_workspace();
        // A full-name folder: the vector store refuses one reached by a short (8.3) name or a link.
        let data = TempDir::in_workspace();
        let cache = Cache::new(data.0.clone());
        let file = root.0.join("router.rs");
        fs::write(&file, "pub fn route_apple() {}").unwrap();
        for dir in [".git", "node_modules", "target"] {
            fs::create_dir(root.0.join(dir)).unwrap();
            fs::write(
                root.0.join(dir).join("ignored.rs"),
                "pub fn route_apple() {}",
            )
            .unwrap();
        }
        fs::write(root.0.join(".env"), "apple sentinel").unwrap();
        let fake = FakeOllama::start(|_, _| panic!("keyword search needs no server calls"));
        let client = OllamaClient::new(fake.addr).unwrap();
        let folders = [root.0.to_string_lossy().into_owned()];
        let cancel = CancelToken::new();
        let prompt = |text| {
            workspace_prompt(
                &cache,
                &client,
                &folders,
                Query {
                    chat: "chat",
                    text,
                    allowance: 1700,
                    model: "off",
                    cpu_only: true,
                },
                &cancel,
                || true,
            )
        };
        let first = prompt("apple");
        assert_eq!(first.map, "router.rs: route_apple\n");
        assert!(first.excerpts.contains("route_apple"));
        fs::write(&file, "pub fn route_grape() {}").unwrap();
        cache.invalidate(&[file.to_str().unwrap()]);
        assert!(prompt("apple").excerpts.is_empty());
        assert!(prompt("grape").excerpts.contains("route_grape"));
    }

    #[test]
    fn local_embeddings_are_reused_by_content_and_replaced_after_edit() {
        let root = TempDir::in_workspace();
        // A full-name folder: the vector store refuses one reached by a short (8.3) name or a link.
        let data = TempDir::in_workspace();
        let cache = Cache::new(data.0.clone());
        let file = root.0.join("router.rs");
        fs::write(&file, "pub fn recognize() {}").unwrap();
        let fake = FakeOllama::start(|request, stream| match request.path.as_str() {
            "/api/tags" => json_reply(
                stream,
                200,
                &json!({"models": [{"name":"nomic-embed-text:latest","digest":"fake"}]}),
            ),
            "/api/embed" => {
                let input = request.body["input"].as_array().unwrap();
                assert!(input[0].as_str().unwrap().starts_with("search_query: "));
                // One over-long input is shortened by Ollama instead of failing the batch.
                assert_eq!(request.body["truncate"], true);
                json_reply(
                    stream,
                    200,
                    &json!({"embeddings": vec![vec![1.0, 0.0]; input.len()]}),
                );
            }
            path => panic!("Unexpected fake request {path}"),
        });
        let client = OllamaClient::new(fake.addr).unwrap();
        let folders = [root.0.to_string_lossy().into_owned()];
        let cancel = CancelToken::new();
        let prompt = |cpu_only| {
            workspace_prompt(
                &cache,
                &client,
                &folders,
                Query {
                    chat: "chat",
                    text: "classify",
                    allowance: 1700,
                    model: "",
                    cpu_only,
                },
                &cancel,
                || true,
            )
        };
        assert!(prompt(true).excerpts.contains("recognize"));
        let stored = cache_path(&cache, &folders[0]);
        assert_eq!(
            Stored::load(&stored, "nomic-embed-text:latest:fake")
                .vectors
                .len(),
            1
        );
        assert!(prompt(false).excerpts.contains("recognize"));
        fs::write(&file, "pub fn classify() {}").unwrap();
        cache.invalidate(&[file.to_str().unwrap()]);
        assert!(prompt(true).excerpts.contains("classify"));
        let embeddings = fake
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path == "/api/embed")
            .map(|(_, body)| {
                (
                    body["input"].as_array().unwrap().len(),
                    body.get("options").cloned(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            embeddings.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            [2, 1, 2]
        );
        assert_eq!(embeddings[0].1, Some(json!({"num_gpu": 0})));
        assert_eq!(embeddings[1].1, None);
        assert_eq!(embeddings[2].1, Some(json!({"num_gpu": 0})));
        // The model list is asked once for the chat, not on every turn.
        assert_eq!(
            fake.requests
                .lock()
                .unwrap()
                .iter()
                .filter(|(path, _)| path == "/api/tags")
                .count(),
            1
        );
        assert_eq!(
            Stored::load(&stored, "nomic-embed-text:latest:fake")
                .vectors
                .len(),
            1
        );
    }

    fn embedding_prompt(
        cache: &Cache,
        client: &OllamaClient,
        folders: &[String],
        chat: &str,
        model: &str,
    ) -> Prompt {
        workspace_prompt(
            cache,
            client,
            folders,
            Query {
                chat,
                text: "classify",
                allowance: 1700,
                model,
                cpu_only: true,
            },
            &CancelToken::new(),
            || true,
        )
    }

    /// H5: after a failed embedding request, the chat uses keyword search for a while instead
    /// of paying the model list and the timeout every turn, and says so once.
    #[test]
    fn an_embedding_failure_pauses_semantic_search_for_the_chat_and_notes_it_once() {
        let root = TempDir::in_workspace();
        // A full-name folder: the vector store refuses one reached by a short (8.3) name or a link.
        let data = TempDir::in_workspace();
        let cache = Cache::new(data.0.clone());
        fs::write(root.0.join("router.rs"), "pub fn classify() {}").unwrap();
        let fake = FakeOllama::start(|request, stream| match request.path.as_str() {
            "/api/tags" => json_reply(
                stream,
                200,
                &json!({"models": [{"name":"nomic-embed-text:latest","digest":"fake"}]}),
            ),
            "/api/embed" => json_reply(stream, 500, &json!({"error": "out of memory"})),
            path => panic!("Unexpected fake request {path}"),
        });
        let client = OllamaClient::new(fake.addr).unwrap();
        let folders = [root.0.to_string_lossy().into_owned()];
        let calls = || fake.requests.lock().unwrap().len();
        let first = embedding_prompt(&cache, &client, &folders, "one", "");
        assert!(
            first.excerpts.contains("classify"),
            "keyword search still works"
        );
        assert_eq!(
            first.record["note"],
            "The local embedding request failed. Used keyword search."
        );
        assert!(first.chat_note.unwrap().contains("keyword search"));
        assert_eq!(calls(), 2);
        let second = embedding_prompt(&cache, &client, &folders, "one", "");
        assert_eq!(calls(), 2, "paused: no model list, no embedding request");
        assert!(second.record["note"].as_str().unwrap().contains("paused"));
        assert_eq!(second.chat_note, None, "the chat note is shown once");
        assert!(second.excerpts.contains("classify"));
        // Another chat is not paused by this one.
        let other = embedding_prompt(&cache, &client, &folders, "two", "");
        assert_eq!(calls(), 4);
        assert!(other.chat_note.is_some());
    }

    /// H5: a cloud model name is never used (the settings refuse it too), and Off in any
    /// letter case means keyword search alone; neither asks Ollama anything.
    #[test]
    fn cloud_and_off_settings_never_ask_ollama() {
        let root = TempDir::in_workspace();
        // A full-name folder: the vector store refuses one reached by a short (8.3) name or a link.
        let data = TempDir::in_workspace();
        let cache = Cache::new(data.0.clone());
        fs::write(root.0.join("router.rs"), "pub fn classify() {}").unwrap();
        let fake = FakeOllama::start(|request, _| panic!("Unexpected request {}", request.path));
        let client = OllamaClient::new(fake.addr).unwrap();
        let folders = [root.0.to_string_lossy().into_owned()];
        for (chat, model) in [("a", "nomic-embed-text:cloud"), ("b", "example-cloud")] {
            let prompt = embedding_prompt(&cache, &client, &folders, chat, model);
            assert!(prompt.record["note"].as_str().unwrap().contains("cloud"));
            assert!(prompt.chat_note.is_some());
        }
        for (chat, model) in [("c", "off"), ("d", "Off"), ("e", " OFF ")] {
            let prompt = embedding_prompt(&cache, &client, &folders, chat, model);
            assert_eq!(
                prompt.record["note"],
                "Embedding search is off. Used keyword search."
            );
            assert_eq!(
                prompt.chat_note, None,
                "Off is the owner's choice, not a failure"
            );
        }
        assert!(fake.requests.lock().unwrap().is_empty());
    }

    /// H5: the vector cap evicts the least recently used vectors, not arbitrary ones.
    #[test]
    fn the_vector_cap_evicts_least_recently_used_first() {
        let mut store = Stored {
            version: VERSION,
            model: "m".into(),
            clock: 0,
            vectors: BTreeMap::new(),
        };
        let key = |i: usize| format!("{i:04}");
        store.update(
            &HashSet::new(),
            (0..MAX_CACHED_VECTORS)
                .map(|i| (key(i), vec![1.0]))
                .collect(),
        );
        assert_eq!(store.vectors.len(), MAX_CACHED_VECTORS);
        // The first keys sort first, so a by-key eviction would remove them: touch them.
        let touched: HashSet<_> = (0..4).map(key).collect();
        store.update(&touched, Vec::new());
        store.update(
            &HashSet::new(),
            (0..4).map(|i| (format!("new{i}"), vec![1.0])).collect(),
        );
        assert_eq!(store.vectors.len(), MAX_CACHED_VECTORS);
        for i in 0..4 {
            assert!(
                store.vectors.contains_key(&key(i)),
                "recently used {i} kept"
            );
            assert!(store.vectors.contains_key(&format!("new{i}")));
        }
        for i in 4..8 {
            assert!(
                !store.vectors.contains_key(&key(i)),
                "least recently used {i} evicted"
            );
        }
        assert!(store.vectors.contains_key(&key(8)));
    }

    /// H5: a walk cut short by its entry limit is recorded as partial, noted once in the
    /// chat, and does not shrink the cache to the part it saw.
    #[test]
    fn a_partial_walk_is_recorded_and_merged_into_the_cache() {
        let root = TempDir::in_workspace();
        // A full-name folder: the vector store refuses one reached by a short (8.3) name or a link.
        let data = TempDir::in_workspace();
        let cache = Cache::new(data.0.clone());
        let late = root.0.join("zz-late");
        fs::create_dir(&late).unwrap();
        fs::write(late.join("late.rs"), "pub fn late_owl() {}").unwrap();
        let fake = FakeOllama::start(|request, _| panic!("Unexpected request {}", request.path));
        let client = OllamaClient::new(fake.addr).unwrap();
        let folders = [root.0.to_string_lossy().into_owned()];
        let key = folders[0].as_str();
        let prompt = |chat| embedding_prompt(&cache, &client, &folders, chat, "off");
        let first = prompt("one");
        assert_eq!(first.record["partial"], false);
        assert_eq!(first.chat_note, None);
        assert!(first.map.contains("late.rs"));
        assert_eq!(cache.cached_files(key), 1);
        // A folder that sorts first and holds more entries than the walk may visit.
        let bulk = root.0.join("aa-bulk");
        fs::create_dir(&bulk).unwrap();
        for i in 0..=crate::dev::tools::CONTEXT_WALK_MAX_ENTRIES {
            fs::write(bulk.join(format!("{i}.txt")), "").unwrap();
        }
        let partial = prompt("one");
        assert_eq!(partial.record["partial"], true);
        assert!(
            partial.record["note"]
                .as_str()
                .unwrap()
                .contains("only part of the workspace")
        );
        assert!(partial.chat_note.unwrap().contains("too large"));
        assert_eq!(prompt("one").chat_note, None, "noted once per chat");
        assert!(
            cache.cached_files(key) > 1,
            "the partial walk added what it saw"
        );
        assert!(
            cache.is_cached(key, &late.join("late.rs")),
            "and kept what it did not reach"
        );
    }
}
