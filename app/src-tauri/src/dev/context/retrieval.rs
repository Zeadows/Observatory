//! Local retrieval over the checked workspace snapshot. The in-memory keyword index
//! has no database dependency. A reranker can be added between rank() and prompt selection.

use super::{Cache, MAX_WORKSPACES, Source, repository_map, words};
use crate::chat::service::js_len;
use crate::dev::tools::js_slice;
use observatory_chats::{JsonValue, Settings, write_atomic};
use observatory_ollama::{CancelToken, OllamaClient};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(crate) const EMBEDDING_KEY: &str = "workspaceEmbeddingModel";
const DEFAULT_MODEL: &str = "nomic-embed-text";
const VERSION: u32 = 1;
const MAX_CACHED_VECTORS: usize = 256;
const MAX_CACHE_BYTES: u64 = 16 * 1024 * 1024;
const CHUNK_CHARS: usize = 980;
const MAX_CHUNKS_PER_FILE: usize = 64;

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
                .filter(|s| *s >= 0.45)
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
    vectors: BTreeMap<String, Vec<f32>>,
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
                vectors: BTreeMap::new(),
            })
    }
}

fn cache_path(cache: &Cache, root: &str) -> PathBuf {
    cache
        .embedding_dir
        .join(format!("{}.json", hash(root.as_bytes())))
}

fn add_semantic(
    cache: &Cache,
    client: &OllamaClient,
    folders: &[String],
    matches: &mut [Match<'_>],
    query: &str,
    setting: &str,
    cancel: &CancelToken,
) -> Result<String, &'static str> {
    if setting == "off" {
        return Err("Embedding search is off. Used keyword search.");
    }
    let name = if setting.is_empty() {
        DEFAULT_MODEL
    } else {
        setting
    };
    let model = client
        .clone()
        .with_timeout(Duration::from_secs(2))
        .list_models()
        .map_err(|_| "Could not list local embedding models. Used keyword search.")?
        .into_iter()
        .find(|m| {
            m.name == name
                || m.name.strip_suffix(":latest") == Some(name)
                || (setting.is_empty()
                    && m.name.split_once(':').is_some_and(|(stem, _)| stem == name))
        })
        .ok_or("The embedding model is not installed. Used keyword search.")?;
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
        .embed(&model.name, &inputs, cancel)
        .map_err(|_| "The local embedding request failed. Used keyword search.")?
        .into_iter();
    let query_vector = vectors
        .next()
        .ok_or("Ollama returned no query embedding. Used keyword search.")?;
    for m in matches.iter_mut() {
        m.semantic = cached[m.workspace]
            .as_ref()
            .and_then(|store| store.vectors.get(&m.chunk.key))
            .and_then(|vector| cosine(&query_vector, vector));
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
            for (workspace, (path, new)) in paths.iter().zip(additions).enumerate() {
                let mut store = Stored::load(path, &identity);
                let current: HashSet<_> = matches
                    .iter()
                    .filter(|m| m.workspace == workspace)
                    .map(|m| m.chunk.key.as_str())
                    .collect();
                store
                    .vectors
                    .retain(|key, _| current.contains(key.as_str()));
                while store.vectors.len() + new.len() > MAX_CACHED_VECTORS {
                    store.vectors.pop_first();
                }
                store.vectors.extend(new);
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
}

pub(crate) struct Query<'a> {
    pub text: &'a str,
    pub allowance: usize,
    pub model: &'a str,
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
        text: query,
        allowance,
        model,
    } = query;
    let empty = |note: &str| Prompt {
        map: String::new(),
        excerpts: String::new(),
        record: json!({"note": note, "budget": allowance}),
    };
    if allowance < 100 {
        return empty("There was too little room for workspace context.");
    }
    let folders = &folders[..folders.len().min(MAX_WORKSPACES)];
    let workspaces: Vec<_> = folders
        .iter()
        .map(|root| cache.snapshot(root, cancel))
        .collect();
    if cancel.is_cancelled() || !allowed() {
        return empty(
            "Workspace context was skipped because the run stopped or read approval changed.",
        );
    }
    let indexed: Vec<_> = workspaces
        .iter()
        .enumerate()
        .flat_map(|(workspace, files)| files.iter().map(move |file| (file.as_ref(), workspace)))
        .collect();
    let map = repository_map(
        &workspaces.iter().flatten().cloned().collect::<Vec<_>>(),
        query,
        allowance / 2,
        folders.len() > 1,
    );
    let mut matches = keyword(query, &indexed);
    let note = if allowance < 400 {
        matches.clear();
        "There was too little room for workspace excerpts.".to_owned()
    } else if matches.is_empty() || query.trim().is_empty() || cancel.is_cancelled() {
        "No workspace text was available for retrieval.".to_owned()
    } else {
        add_semantic(cache, client, folders, &mut matches, query, model, cancel)
            .unwrap_or_else(str::to_owned)
    };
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
            "chars": js_len(text), "keywordMatch": m.keyword > 0, "embeddingMatch": m.semantic.is_some_and(|s| s >= 0.45)}));
    }
    Prompt {
        record: json!({"note": note, "budget": allowance, "filesMapped": map.lines().count(),
            "mapChars": js_len(&map), "excerptChars": js_len(&excerpts), "excerpts": selected}),
        map,
        excerpts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeOllama, TempDir, json_reply};
    use std::fs;

    #[test]
    fn keyword_retrieval_skips_noise_and_reindexes_tool_changes() {
        let root = TempDir::in_workspace();
        let data = TempDir::new();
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
                    text,
                    allowance: 1700,
                    model: "off",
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
        let data = TempDir::new();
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
        let prompt = || {
            workspace_prompt(
                &cache,
                &client,
                &folders,
                Query {
                    text: "classify",
                    allowance: 1700,
                    model: "",
                },
                &cancel,
                || true,
            )
        };
        assert!(prompt().excerpts.contains("recognize"));
        let stored = cache_path(&cache, &folders[0]);
        assert_eq!(
            Stored::load(&stored, "nomic-embed-text:latest:fake")
                .vectors
                .len(),
            1
        );
        assert!(prompt().excerpts.contains("recognize"));
        fs::write(&file, "pub fn classify() {}").unwrap();
        cache.invalidate(&[file.to_str().unwrap()]);
        assert!(prompt().excerpts.contains("classify"));
        let embeddings = fake
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path == "/api/embed")
            .map(|(_, body)| body["input"].as_array().unwrap().len())
            .collect::<Vec<_>>();
        assert_eq!(embeddings, [2, 1, 2]);
        assert_eq!(
            Stored::load(&stored, "nomic-embed-text:latest:fake")
                .vectors
                .len(),
            1
        );
    }
}
