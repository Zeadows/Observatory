//! Which notes go with a message: the pinned ones, then the ones that match it, as many as the
//! budget holds. The ranking is the one Knowledge and workspace context use.

use super::store::{Memory, Scope};
use crate::knowledge::search::{Room, matching, useful_words};
use crate::retrieval::{SEMANTIC_MIN, cost, fused_scores, word_weight};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// The most matching notes sent with one message, whatever the budget would hold.
const MOST_MATCHED: usize = 6;
/// What the text around each note costs, in characters.
const AROUND: usize = 24;

/// A note that may be sent, and the scope it is from.
#[derive(Clone, Copy)]
pub struct Candidate<'a> {
    pub scope: &'a Scope,
    pub note: &'a Memory,
}

impl Candidate<'_> {
    /// Its size in the budget.
    pub fn size(&self, per_token: f64) -> usize {
        cost(&self.note.title, per_token)
            + cost(&self.note.body, per_token)
            + cost(&self.scope.name(), per_token)
            + AROUND
    }
}

#[derive(Debug, Default)]
pub struct Chosen {
    /// As the record keeps them, in the order they are sent.
    pub notes: Vec<Value>,
    /// Pinned notes the budget had no room for.
    pub pinned_left_out: usize,
}

/// Each note's keyword score: it needs half of the question's useful words, and never more
/// than two.
fn keyword_scores(notes: &[Candidate<'_>], query: &str) -> Vec<usize> {
    let wanted = useful_words(query);
    if wanted.is_empty() {
        return vec![0; notes.len()];
    }
    let needed = wanted.len().div_ceil(2).clamp(1, 2);
    let found: Vec<HashSet<&str>> = notes
        .iter()
        .map(|c| {
            let text = format!("{}\n{}", c.note.title, c.note.body).to_lowercase();
            matching(&text, &wanted)
        })
        .collect();
    let mut frequency: HashMap<&str, usize> = HashMap::new();
    for word in found.iter().flatten() {
        *frequency.entry(word).or_default() += 1;
    }
    found
        .iter()
        .map(|words| {
            if words.len() < needed {
                return 0;
            }
            words.iter().map(|w| word_weight(frequency[w])).sum()
        })
        .collect()
}

/// `query` is `None` for a message that asks nothing (a greeting): only pinned notes go.
/// `similar` has each candidate's similarity, where there is one.
pub fn choose(
    notes: &[Candidate<'_>],
    query: Option<&str>,
    similar: &[Option<f32>],
    room: Room,
) -> Chosen {
    let mut out = Chosen::default();
    let mut left = room.chars;
    let mut take = |c: &Candidate<'_>, keyword: bool, meaning: bool| {
        let size = c.size(room.per_token);
        if size > left {
            return false;
        }
        left -= size;
        out.notes.push(json!({
            "scope": c.scope.id(),
            "scopeName": c.scope.name(),
            "id": c.note.id,
            "title": c.note.title,
            "text": c.note.body,
            "pinned": c.note.pinned_at.is_some(),
            "keywordMatch": keyword,
            "embeddingMatch": meaning,
        }));
        true
    };
    let mut pinned: Vec<&Candidate<'_>> = notes
        .iter()
        .filter(|c| c.note.pinned_at.is_some())
        .collect();
    pinned.sort_by(|a, b| {
        (a.scope.is_about(), &a.note.pinned_at).cmp(&(b.scope.is_about(), &b.note.pinned_at))
    });
    let mut left_out = 0;
    for c in pinned {
        if !take(c, false, false) {
            left_out += 1;
        }
    }
    if let Some(query) = query {
        let keywords = keyword_scores(notes, query);
        let scored: Vec<(usize, Option<f32>)> = keywords
            .iter()
            .enumerate()
            .map(|(i, k)| (*k, similar.get(i).copied().flatten()))
            .collect();
        let scores = fused_scores(&scored);
        let mut ranked: Vec<usize> = (0..notes.len())
            .filter(|&i| scores[i] > 0 && notes[i].note.pinned_at.is_none())
            .collect();
        ranked.sort_by_key(|&i| std::cmp::Reverse(scores[i]));
        let mut matched = 0;
        for i in ranked {
            if matched == MOST_MATCHED {
                break;
            }
            let meaning = scored[i].1.is_some_and(|s| s >= SEMANTIC_MIN);
            if take(&notes[i], scored[i].0 > 0, meaning) {
                matched += 1;
            }
        }
    }
    out.pinned_left_out = left_out;
    out
}

/// The notes as they go to the model, before they are marked as data.
pub fn message_text(notes: &[Value]) -> String {
    let s = |n: &Value, key: &str| n[key].as_str().unwrap_or_default().to_owned();
    notes
        .iter()
        .map(|n| {
            format!(
                "[{}] {}\n{}",
                s(n, "scopeName"),
                s(n, "title"),
                s(n, "text")
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}
