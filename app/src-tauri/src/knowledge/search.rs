//! The passages for one question: keyword and vector search over the chosen collections, fused
//! as H5 does for workspace files, then as many passages as the budget holds.

use super::index::Embedding;
use super::passages::Passage;
use super::store::{Collection, Document};
use crate::dev::tools::js_slice;
use crate::retrieval::{
    SEMANTIC_MIN, cosine, cost, drop_filler, each_word, fit, fused_scores, hash, query_input,
    word_weight, words,
};
use observatory_ollama::{CancelToken, OllamaClient};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// A question before a reply should not wait long for its embedding.
pub(crate) const QUERY_TIMEOUT: Duration = Duration::from_secs(15);
/// Passages from one file, so one long document does not fill the answer.
const PER_FILE: usize = 4;
/// With less room than this (in characters) nothing is searched.
pub const LEAST_ROOM: usize = 400;
/// A question with fewer useful words also searches for the question before it.
const SHORT_QUESTION: usize = 4;

/// Words that say nothing about the subject.
const STOP_WORDS: &[&str] = &[
    "a", "about", "all", "also", "an", "and", "any", "are", "as", "at", "be", "been", "but", "by",
    "can", "could", "did", "do", "does", "find", "for", "from", "get", "give", "had", "has",
    "have", "he", "her", "his", "how", "if", "in", "into", "is", "it", "its", "just", "know",
    "like", "me", "more", "my", "no", "not", "of", "on", "one", "or", "our", "please", "say",
    "she", "should", "so", "some", "tell", "than", "that", "the", "their", "them", "then", "there",
    "these", "they", "this", "to", "up", "use", "was", "we", "were", "what", "when", "where",
    "which", "who", "why", "will", "with", "would", "you", "your",
];

/// A message made of only these (and stop words) asks nothing, so nothing is searched.
const SMALL_TALK: &[&str] = &[
    "bye", "cheers", "cool", "good", "great", "hello", "hey", "hi", "morning", "nice", "ok",
    "okay", "perfect", "thank", "thanks",
];

/// Whether a message is only a greeting or a thank-you.
pub fn is_small_talk(text: &str) -> bool {
    let found = useful_words(text);
    !found.is_empty() && found.iter().all(|w| SMALL_TALK.contains(&w.as_str()))
}

/// The words of a question worth looking for.
pub fn useful_words(text: &str) -> HashSet<String> {
    let mut found = words(text);
    for stop in STOP_WORDS {
        found.remove(*stop);
    }
    drop_filler(&mut found);
    found
}

/// What to search for: the newest question, with the one before it when the newest is too
/// short to search by itself ("and the second one?").
pub fn search_text(question: &str, previous: Option<&str>) -> String {
    match previous {
        Some(previous) if useful_words(question).len() < SHORT_QUESTION => {
            format!("{question}\n{previous}")
        }
        _ => question.to_owned(),
    }
}

/// One indexed file, ready to search.
pub struct Searchable {
    pub collection: Arc<Collection>,
    /// The row's place in the collection.
    pub row: usize,
    pub document: Arc<Document>,
}

struct Hit<'a> {
    file: &'a Searchable,
    index: usize,
    keyword: usize,
    semantic: Option<f32>,
}

impl Hit<'_> {
    fn passage(&self) -> &Passage {
        &self.file.document.passages[self.index]
    }
}

/// Which of the `wanted` words a text in lower case has, without copying it.
pub(crate) fn matching<'w>(lower: &str, wanted: &'w HashSet<String>) -> HashSet<&'w str> {
    let mut found = HashSet::new();
    each_word(lower, true, |word| {
        if let Some(word) = wanted.get(word) {
            found.insert(word.as_str());
        }
    });
    found
}

/// Every passage with its keyword score. A passage counts only when it (with its file's name
/// and heading) has enough of the question's words: half of them, and never more than two.
fn keyword_hits<'a>(files: &'a [Searchable], query: &str) -> Vec<Hit<'a>> {
    let wanted = useful_words(query);
    let needed = wanted.len().div_ceil(2).clamp(1, 2);
    let mut frequency: HashMap<&str, usize> = HashMap::new();
    let mut found: Vec<(Hit<'a>, HashSet<&str>, HashSet<&str>)> = Vec::new();
    for file in files {
        let label = file.collection.files[file.row].label.to_lowercase();
        let in_label = matching(&label, &wanted);
        for (index, lower) in file.document.lower.iter().enumerate() {
            let in_text = matching(lower, &wanted);
            for word in &in_text {
                *frequency.entry(word).or_default() += 1;
            }
            let hit = Hit {
                file,
                index,
                keyword: 0,
                semantic: None,
            };
            found.push((hit, in_label.clone(), in_text));
        }
    }
    let weight = |word: &&str| word_weight(frequency.get(word).copied().unwrap_or(0));
    found
        .into_iter()
        .map(|(mut hit, in_label, in_text)| {
            // A file named after the subject is not enough by itself: its text must match too.
            if !in_text.is_empty() && in_text.union(&in_label).count() >= needed {
                hit.keyword = in_text.iter().map(weight).sum::<usize>()
                    + in_label.iter().map(weight).sum::<usize>();
            }
            hit
        })
        .collect()
}

/// Adds similarities. Returns why not, if the question could not be embedded.
fn add_semantic(
    hits: &mut [Hit<'_>],
    client: &OllamaClient,
    embedding: &Embedding,
    cpu_only: bool,
    query: &str,
    cancel: &CancelToken,
) -> Option<String> {
    let Embedding::Ready { name, identity } = embedding else {
        return embedding.problem();
    };
    let usable = |h: &Hit<'_>| h.file.document.model.as_ref() == Some(identity);
    if !hits.iter().any(usable) {
        return Some(
            "These collections have no vectors from the current embedding model, so passages were found by keywords only. Index them again in Library › Knowledge."
                .to_owned(),
        );
    }
    let input = [query_input(name, &js_slice(query, 2000))];
    let vector = client
        .clone()
        .with_timeout(QUERY_TIMEOUT)
        .embed(name, &input, cpu_only, cancel)
        .ok()
        .and_then(|v| v.into_iter().next());
    let Some(vector) = vector else {
        return Some(
            "The question could not be embedded, so passages were found by keywords only."
                .to_owned(),
        );
    };
    let mut left_out = HashSet::new();
    for hit in hits.iter_mut() {
        if usable(hit) {
            hit.semantic = hit
                .file
                .document
                .vector(hit.index)
                .and_then(|v| cosine(&vector, v));
        } else {
            left_out.insert((hit.file.collection.id.as_str(), hit.file.row));
        }
    }
    (!left_out.is_empty()).then(|| {
        format!(
            "{} of the files have no vectors from the current embedding model and were searched by keywords only. Index them again in Library › Knowledge.",
            left_out.len()
        )
    })
}

/// How a passage's place reads: `page 3` or `lines 10–24`.
pub fn place(p: &Passage) -> Option<String> {
    match (p.page, p.line, p.last_line) {
        (Some(page), ..) => Some(format!("page {page}")),
        (None, Some(a), Some(b)) if a != b => Some(format!("lines {a}–{b}")),
        (None, Some(a), _) => Some(format!("line {a}")),
        _ => None,
    }
}

pub fn text_hash(text: &str) -> String {
    hash(text.as_bytes())
}

/// How much may be sent: this many characters, at this many characters for a token.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    pub chars: usize,
    pub per_token: f64,
}

/// What to search with and how much may be sent.
pub struct Ask<'a> {
    pub query: &'a str,
    pub room: Room,
    pub embedding: &'a Embedding,
    pub cpu_only: bool,
}

/// The passages chosen, in the order they are sent, for the record; and a note when embedding
/// search was not used.
pub struct Found {
    pub passages: Vec<Value>,
    pub note: Option<String>,
}

pub fn find(
    files: &[Searchable],
    client: &OllamaClient,
    ask: &Ask<'_>,
    cancel: &CancelToken,
) -> Found {
    let mut hits = keyword_hits(files, ask.query);
    if hits.is_empty() || ask.query.trim().is_empty() {
        return Found {
            passages: Vec::new(),
            note: None,
        };
    }
    let note = add_semantic(
        &mut hits,
        client,
        ask.embedding,
        ask.cpu_only,
        ask.query,
        cancel,
    );
    let scores = fused_scores(
        &hits
            .iter()
            .map(|h| (h.keyword, h.semantic))
            .collect::<Vec<_>>(),
    );
    let mut ranked: Vec<(usize, Hit<'_>)> = scores
        .into_iter()
        .zip(hits)
        .filter(|(score, _)| *score > 0)
        .collect();
    ranked.sort_by_key(|(score, _)| std::cmp::Reverse(*score));

    let Room {
        chars: mut left,
        per_token,
    } = ask.room;
    let mut per_file: HashMap<(&str, usize), usize> = HashMap::new();
    let mut sent = HashSet::new();
    let mut passages = Vec::new();
    for (_, hit) in &ranked {
        let row = &hit.file.collection.files[hit.file.row];
        let count = per_file
            .entry((hit.file.collection.id.as_str(), hit.file.row))
            .or_default();
        let passage = hit.passage();
        // The heading line of each passage costs room too.
        let size = |text: &str| cost(text, per_token);
        let around = size(&row.label)
            + size(&hit.file.collection.name)
            + passage.heading.as_deref().map_or(0, size)
            + 40;
        let chars = size(&passage.text);
        let fits = chars + around <= left;
        // A passage is sent whole, unless even the best one is too long for the room.
        if *count >= PER_FILE || (!fits && !(passages.is_empty() && left > around + 200)) {
            continue;
        }
        let text = if fits {
            passage.text.clone()
        } else {
            fit(&passage.text, left - around, per_token).to_owned()
        };
        let digest = text_hash(&passage.text);
        // The same text in two files is sent once.
        if !sent.insert(digest.clone()) {
            continue;
        }
        *count += 1;
        left = left.saturating_sub(size(&text) + around);
        passages.push(json!({
            "collectionId": hit.file.collection.id,
            "collection": hit.file.collection.name,
            "fileId": row.id,
            "file": row.label,
            "heading": passage.heading,
            "page": passage.page,
            "place": place(passage),
            "text": text,
            "cut": !fits,
            "hash": digest,
            "keywordMatch": hit.keyword > 0,
            "embeddingMatch": hit.semantic.is_some_and(|s| s >= SEMANTIC_MIN),
        }));
    }
    Found { passages, note }
}

/// The passages as they go to the model, before they are marked as data.
pub fn message_text(passages: &[Value]) -> String {
    let s = |p: &Value, key: &str| p[key].as_str().map(str::to_owned);
    passages
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let from: Vec<String> = [
                s(p, "collection"),
                s(p, "file"),
                s(p, "heading"),
                s(p, "place"),
            ]
            .into_iter()
            .flatten()
            .collect();
            format!(
                "[{}] {}\n{}",
                i + 1,
                from.join(" | "),
                p["text"].as_str().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}
