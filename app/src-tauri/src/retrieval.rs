//! What the two local searches share: workspace context (H5, `dev/context`) and knowledge
//! collections (S16, `knowledge`). Which embedding model is used, how its inputs are written,
//! and how keyword and vector results become one order.

use observatory_chats::{JsonValue, Settings};
use observatory_ollama::ModelSummary;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

pub(crate) const EMBEDDING_KEY: &str = "workspaceEmbeddingModel";
pub(crate) const EMBEDDING_CPU_KEY: &str = "workspaceEmbeddingCpu";
pub(crate) const DEFAULT_MODEL: &str = "nomic-embed-text";
/// The cosine similarity from which an embedding match counts.
pub(crate) const SEMANTIC_MIN: f32 = 0.45;

pub(crate) fn embedding_setting(settings: &Settings) -> &str {
    settings
        .get(EMBEDDING_KEY)
        .and_then(JsonValue::as_str)
        .unwrap_or_default()
}

/// The model name to look for: the setting, or the default when it is empty.
pub(crate) fn wanted_model(setting: &str) -> &str {
    let setting = setting.trim();
    if setting.is_empty() {
        DEFAULT_MODEL
    } else {
        setting
    }
}

/// Why no embedding model can be used, before Ollama is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unusable {
    /// The setting turns embedding search off (any letter case).
    Off,
    /// A cloud model, which is never used for embeddings.
    Cloud,
}

pub(crate) fn check_setting(setting: &str) -> Result<(), Unusable> {
    if setting.trim().eq_ignore_ascii_case("off") {
        Err(Unusable::Off)
    } else if crate::local_ai::names::is_cloud(setting.trim()) {
        Err(Unusable::Cloud)
    } else {
        Ok(())
    }
}

/// The installed local model the setting means. Only the default may match another tag.
pub(crate) fn pick_model(models: Vec<ModelSummary>, setting: &str) -> Option<ModelSummary> {
    let name = wanted_model(setting);
    models
        .into_iter()
        .filter(|m| !crate::local_ai::names::is_cloud(&m.name))
        .find(|m| {
            m.name == name
                || m.name.strip_suffix(":latest") == Some(name)
                || (setting.trim().is_empty()
                    && m.name.split_once(':').is_some_and(|(stem, _)| stem == name))
        })
}

/// Vectors are only comparable when they come from exactly the same model.
pub(crate) fn model_identity(model: &ModelSummary) -> Option<String> {
    model
        .digest
        .as_ref()
        .map(|digest| format!("{}:{digest}", model.name))
}

fn is_nomic(model: &str) -> bool {
    model.starts_with("nomic-embed-text")
}

/// A question, as the model wants it written.
pub(crate) fn query_input(model: &str, text: &str) -> String {
    let lead = if is_nomic(model) {
        "search_query: "
    } else {
        ""
    };
    format!("{lead}{text}")
}

/// A piece of a document, with where it is from.
pub(crate) fn document_input(model: &str, label: &str, text: &str) -> String {
    let lead = if is_nomic(model) {
        "search_document: "
    } else {
        ""
    };
    format!("{lead}{label}\n{text}")
}

pub(crate) fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|n| format!("{n:02x}"))
        .collect()
}

pub(crate) fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.len() >= 2)
        .map(str::to_lowercase)
        .collect()
}

/// How much one matching word counts: a rare word more than a common one.
pub(crate) fn word_weight(documents_with_it: usize) -> usize {
    1 + 32 / (1 + documents_with_it)
}

/// One score per item from its keyword score and similarity. Both get a vote by rank, without
/// assuming the two are comparable measurements. Weak similarities are ignored. 0: no match.
/// Equal scores keep the order the items came in.
pub(crate) fn fused_scores(items: &[(usize, Option<f32>)]) -> Vec<usize> {
    let mut lexical: Vec<usize> = (0..items.len()).filter(|&i| items[i].0 > 0).collect();
    lexical.sort_by_key(|&i| std::cmp::Reverse(items[i].0));
    let mut semantic: Vec<(usize, f32)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, (_, s))| s.filter(|s| *s >= SEMANTIC_MIN).map(|s| (i, s)))
        .collect();
    semantic.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut scores: BTreeMap<usize, usize> = BTreeMap::new();
    for (rank, i) in lexical.into_iter().enumerate() {
        *scores.entry(i).or_default() += 6000 / (12 + rank);
    }
    for (rank, (i, _)) in semantic.into_iter().enumerate() {
        *scores.entry(i).or_default() += 5000 / (12 + rank);
    }
    (0..items.len())
        .map(|i| scores.get(&i).copied().unwrap_or(0))
        .collect()
}

pub(crate) fn cosine(a: &[f32], b: &[f32]) -> Option<f32> {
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
