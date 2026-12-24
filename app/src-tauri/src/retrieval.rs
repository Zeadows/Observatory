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

/// Scripts written without spaces between words: Thai, Lao, Burmese, Khmer, Japanese, Chinese.
fn unspaced(c: char) -> bool {
    matches!(c,
        '\u{0E01}'..='\u{0E3A}' | '\u{0E40}'..='\u{0E4E}'
        | '\u{0E81}'..='\u{0ECE}'
        | '\u{1000}'..='\u{103F}'
        | '\u{1780}'..='\u{17D3}'
        | '\u{3005}'..='\u{3007}' | '\u{3041}'..='\u{3096}' | '\u{309D}'..='\u{309F}'
        | '\u{30A1}'..='\u{30FA}' | '\u{30FC}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}'
        | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}'
        | '\u{FF66}'..='\u{FF9F}' | '\u{20000}'..='\u{3FFFF}')
}

/// Calls `found` for each word of `text`, as it is written there. Where words are not separated
/// by spaces, each pair of neighbouring characters stands for a word. A single such character
/// is a word when it stands alone; a `document` gives every one of them as well, so a question
/// of one character finds it.
pub(crate) fn each_word<'a>(text: &'a str, document: bool, mut found: impl FnMut(&'a str)) {
    #[derive(Clone, Copy, PartialEq)]
    enum Run {
        None,
        Word,
        Unspaced,
    }
    let mut end_run = |run: &'a str, kind: Run| match kind {
        Run::Word if run.len() >= 2 => found(run),
        Run::Unspaced => {
            let mut before = None;
            for (at, c) in run.char_indices() {
                let end = at + c.len_utf8();
                if document || end == run.len() && before.is_none() {
                    found(&run[at..end]);
                }
                if let Some(before) = before {
                    found(&run[before..end]);
                }
                before = Some(at);
            }
        }
        _ => {}
    };
    let (mut start, mut kind) = (0, Run::None);
    for (at, c) in text.char_indices() {
        let now = if unspaced(c) {
            Run::Unspaced
        } else if c.is_alphanumeric() {
            Run::Word
        } else {
            Run::None
        };
        if now != kind {
            end_run(&text[start..at], kind);
            (start, kind) = (at, now);
        }
    }
    end_run(&text[start..], kind);
}

/// The words of a question.
pub(crate) fn words(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    each_word(text, false, |word| {
        out.insert(word.to_lowercase());
    });
    out
}

/// The words of a document, for [`words`] to be looked up in.
pub(crate) fn document_words(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    each_word(text, true, |word| {
        out.insert(word.to_lowercase());
    });
    out
}

/// Common pairs in Chinese that say nothing about the subject.
const FILLER: &[&str] = &[
    "什么", "什麼", "怎么", "怎麼", "么是", "是什", "如何", "可以", "为什", "為什", "哪里", "哪裡",
    "哪个", "多少", "我们", "我們", "你们", "你們", "的是", "我的", "你的", "请问", "請問",
];

/// Takes out what only grammar left of a question in Japanese or Chinese (endings and
/// particles are written in hiragana), unless there is nothing else in it.
pub(crate) fn drop_filler(words: &mut HashSet<String>) {
    let filler = |w: &String| {
        w.chars().all(|c| matches!(c, '\u{3041}'..='\u{309F}')) || FILLER.contains(&w.as_str())
    };
    if words.iter().any(|w| !filler(w)) {
        words.retain(|w| !filler(w));
    }
}

/// Characters that take about a token each: the scripts above, and Korean.
fn dense(c: char) -> bool {
    unspaced(c) || matches!(c, '\u{AC00}'..='\u{D7A3}')
}

fn cost_of(c: char, chars_per_token: f64) -> f64 {
    if dense(c) {
        chars_per_token.max(1.0)
    } else {
        c.len_utf16() as f64
    }
}

/// The size of `text` in a budget counted in characters, where `chars_per_token` of them are a
/// token. A character that is a token by itself takes a whole token's worth.
pub(crate) fn cost(text: &str, chars_per_token: f64) -> usize {
    text.chars()
        .map(|c| cost_of(c, chars_per_token))
        .sum::<f64>()
        .ceil() as usize
}

/// As much of the start of `text` as fits in `room` by [`cost`].
pub(crate) fn fit(text: &str, room: usize, chars_per_token: f64) -> &str {
    let mut used = 0.0;
    for (at, c) in text.char_indices() {
        used += cost_of(c, chars_per_token);
        if used > room as f64 {
            return &text[..at];
        }
    }
    text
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_with_spaces_are_as_they_were_and_others_become_pairs() {
        let set = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect();
        let plain = "The naïve parse_line2 of Привет, a é 7";
        let expected: HashSet<String> = plain
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| word.len() >= 2)
            .map(str::to_lowercase)
            .collect();
        assert_eq!(words(plain), expected);
        assert_eq!(document_words(plain), expected);
        assert_eq!(words("iPhone手机壳"), set(&["iphone", "手机", "机壳"]));
        assert_eq!(words("猫"), set(&["猫"]));
        assert_eq!(document_words("黒猫"), set(&["黒", "猫", "黒猫"]));
        let mut asked = words("船はどこですか");
        drop_filler(&mut asked);
        assert_eq!(asked, set(&["船は"]));
        let mut only = words("どこですか");
        let all = only.clone();
        drop_filler(&mut only);
        assert_eq!(only, all, "nothing else to look for");
    }

    #[test]
    fn a_character_that_is_a_token_costs_a_token() {
        assert_eq!(cost("four", 4.0), 4);
        assert_eq!(cost("锅炉 a", 4.0), 10);
        assert_eq!(cost("한국", 3.0), 6);
        assert_eq!(cost("锅炉", 0.5), 2, "never less than its length");
        assert_eq!(fit("ab锅炉", 7, 4.0), "ab锅");
        assert_eq!(fit("abc", 9, 4.0), "abc");
    }
}
