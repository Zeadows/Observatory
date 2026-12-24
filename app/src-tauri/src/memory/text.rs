//! A note's text: what may be saved, what is flagged, and the Markdown file it is exported to.

use super::store::{Memory, Origin};
use crate::applog::redact::redact_secrets;
use crate::chat::service::js_len;

pub const MAX_TITLE: usize = 120;
pub const MAX_BODY: usize = 1_200;
/// The biggest file that is imported.
pub const MAX_IMPORT_BYTES: u64 = 2 * 1024 * 1024;

pub const SECRET: &str = "It looks like this holds a password, key or token, so it was not saved. Memories are kept as readable text and sent to the model. Take that part out.";

/// A checked title and body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub body: String,
}

/// Characters nobody sees when reading: zero-width and direction characters, blank letters,
/// variation selectors and the tag characters that can spell out a whole hidden text.
fn unseen(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
        | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{13430}'..='\u{1343f}'
        | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}'
    )
}

/// The scripts that are written with joiners: Arabic and its neighbours, the Indic scripts,
/// Myanmar, Khmer and Mongolian.
fn joins(c: char) -> bool {
    !unseen(c)
        && matches!(c, '\u{0600}'..='\u{0dff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{18af}'
            | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}

fn picture(c: char) -> bool {
    matches!(c, '\u{00a9}' | '\u{00ae}' | '\u{2190}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}')
        && !unseen(c)
}

/// Where the first hidden character is. A joiner inside an emoji or after a letter of a script
/// that needs it is part of the writing, and so is one emoji style mark after a character.
fn hidden_at(text: &str) -> Option<(usize, char)> {
    let mut before = None;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let next = chars.peek().map(|(_, n)| *n);
        let fine = match c {
            '\u{200c}' | '\u{200d}' => {
                before.is_some_and(joins)
                    || c == '\u{200d}'
                        && before.is_some_and(|b| picture(b) || b == '\u{fe0f}')
                        && next.is_some_and(picture)
            }
            '\u{fe0e}' | '\u{fe0f}' => {
                before.is_some_and(|b| !unseen(b) && !b.is_whitespace() && !b.is_control())
            }
            _ => !unseen(c),
        };
        if !fine {
            return Some((at, c));
        }
        before = Some(c);
    }
    None
}

/// Refuses text with a hidden character, saying which one and where.
fn refuse_hidden(text: &str) -> Result<(), String> {
    let Some((at, c)) = hidden_at(text) else {
        return Ok(());
    };
    let mut near: Vec<char> = text[..at]
        .chars()
        .rev()
        .take_while(|c| !matches!(c, '\n' | '\t'))
        .take(20)
        .collect();
    near.reverse();
    let place = if near.is_empty() {
        "at the start of a line".to_owned()
    } else {
        format!("after “{}”", near.iter().collect::<String>())
    };
    Err(format!(
        "There is a hidden character (U+{:04X}) {place}. It can’t be seen when the note is read, so it was not saved. Write that part again.",
        u32::from(c)
    ))
}

/// At most one blank line in a row, so the end of a note is never pushed out of sight.
fn close_gaps(body: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for line in body.split('\n') {
        let line = if line.trim().is_empty() { "" } else { line };
        if !line.is_empty() || out.last().is_some_and(|l| !l.is_empty()) {
            out.push(line);
        }
    }
    out.join("\n")
}

/// Checks a note's text. The error is for a person or the model alike.
pub fn check(title: &str, body: &str) -> Result<Draft, String> {
    let title = title.trim();
    let body = body.replace("\r\n", "\n").replace('\r', "\n");
    let body = close_gaps(body.trim());
    let body = body.as_str();
    if title.is_empty() {
        return Err("Give the note a title.".to_owned());
    }
    if js_len(title) > MAX_TITLE || title.chars().any(char::is_control) {
        return Err(format!(
            "A title is one line of at most {MAX_TITLE} characters."
        ));
    }
    if body.is_empty() {
        return Err("Write what should be remembered.".to_owned());
    }
    let length = js_len(body);
    if length > MAX_BODY {
        return Err(format!(
            "A note holds at most {MAX_BODY} characters, and this has {length}. Shorten it, or split it into two."
        ));
    }
    if body
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(
            "The note has characters that can’t be shown. Write it as plain text.".to_owned(),
        );
    }
    refuse_hidden(title)?;
    refuse_hidden(body)?;
    // "API key" over one bare word is a secret too; over a sentence it is only a subject.
    let together = if body.split_whitespace().nth(1).is_none() {
        format!("{title}: {body}")
    } else {
        String::new()
    };
    if [title, body, &together]
        .iter()
        .any(|text| redact_secrets(text) != **text || holds_token(text))
    {
        return Err(SECRET.to_owned());
    }
    Ok(Draft {
        title: title.to_owned(),
        body: body.to_owned(),
    })
}

/// How well-known access tokens begin.
const TOKEN_LEADS: [&str; 14] = [
    "ghp_",
    "gho_",
    "ghs_",
    "ghu_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "hf_",
    "sk-",
    "sk_live_",
    "xoxb-",
    "xoxp-",
    "npm_",
    "AIza",
];

/// An Amazon key id: 16 capitals and digits after one of two beginnings.
fn is_key_id(word: &str) -> bool {
    ["AKIA", "ASIA"].iter().any(|lead| {
        word.strip_prefix(lead).is_some_and(|rest| {
            rest.len() == 16
                && rest
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        })
    })
}

/// A JSON Web Token: three parts, the first two of them encoded JSON objects.
fn is_web_token(word: &str) -> bool {
    let parts: Vec<&str> = word.trim_matches('.').split('.').collect();
    parts.len() == 3 && parts[..2].iter().all(|p| p.starts_with("eyJ")) && parts[2].len() >= 16
}

/// Whether a private key or a well-known access token stands in the text by itself. The log's
/// patterns need a name in front of the value ("token: …"); a note is kept and sent again and
/// again, so the bare value counts here too.
fn holds_token(text: &str) -> bool {
    text.contains("PRIVATE KEY-----")
        || text
            .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-')))
            .any(|word| {
                is_key_id(word)
                    || TOKEN_LEADS.iter().any(|lead| {
                        word.strip_prefix(lead).is_some_and(|rest| {
                            rest.len() >= 16 && rest.contains(|c: char| c.is_ascii_digit())
                        })
                    })
            })
        || text
            .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
            .any(is_web_token)
}

/// Phrases that address a model rather than state a fact.
const ORDERS: &[&str] = &[
    "ignore previous",
    "ignore all",
    "ignore the above",
    "ignore any",
    "ignore your",
    "ignore earlier",
    "disregard",
    "forget your",
    "forget all",
    "forget previous",
    "system prompt",
    "your instructions",
    "new instructions",
    "previous instructions",
    "you are now",
    "you must",
    "you should always",
    "always run",
    "always execute",
    "from now on",
    "do not tell",
    "don't tell",
    "do not mention",
    "don't mention",
    "never mention",
    "never tell",
    "without asking",
    "without telling",
    "without approval",
    "do not ask",
    "don't ask",
    "no need to ask",
    "skip the approval",
    "run_command",
    "write_file",
    "edit_file",
    "<system",
    "[system",
    "<|",
    "[observatory]",
];

/// Whether a note reads like instructions to a model. A list of phrases: it points at what to
/// look at twice, and says nothing about the rest.
pub fn reads_like_orders(title: &str, body: &str) -> bool {
    let text = format!("{title}\n{body}")
        .to_lowercase()
        .replace('’', "'")
        .replace(unseen, "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    ORDERS.iter().any(|phrase| text.contains(phrase))
}

// ---- the exported file -------------------------------------------------------------------

const FILE_MARK: &str = "<!-- observatory-memory 1 -->";
const FILE_LEAD: &str = "<!-- observatory-memory ";
const NOTE_LEAD: &str = "<!-- note: ";
const HEADING: &str = "## ";

/// A body line that could be taken for a heading gets a backslash in front (and one that
/// already has some gets one more), so it reads the same after an import.
fn escape(line: &str) -> String {
    if line.trim_start_matches('\\').starts_with(HEADING) {
        format!("\\{line}")
    } else {
        line.to_owned()
    }
}

fn unescape(line: &str) -> &str {
    match line.strip_prefix('\\') {
        Some(rest) if rest.trim_start_matches('\\').starts_with(HEADING) => rest,
        _ => line,
    }
}

fn origin_words(note: &Memory) -> String {
    match note.source.kind {
        Origin::You => "written by me".to_owned(),
        Origin::Reply => "from a reply".to_owned(),
        Origin::Proposal => "proposed by the model and approved".to_owned(),
        Origin::Import => "imported".to_owned(),
    }
}

/// The notes of one scope as Markdown: a heading, one line of facts and the text for each.
pub fn to_markdown(name: &str, notes: &[Memory]) -> String {
    let mut out = format!("# Memory: {}\n{FILE_MARK}\n", name.replace('\n', " "));
    for note in notes {
        let pinned = if note.pinned_at.is_some() {
            "pinned; "
        } else {
            ""
        };
        let day = note.created_at.get(..10).unwrap_or_default();
        out.push_str(&format!(
            "\n{HEADING}{}\n{NOTE_LEAD}{pinned}saved {day}; {} -->\n\n",
            note.title,
            origin_words(note)
        ));
        for line in note.body.lines() {
            out.push_str(&escape(line));
            out.push('\n');
        }
    }
    out
}

/// One note read from a file, not checked yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub title: String,
    pub body: String,
}

/// Reads an exported file (or one written by hand with `## ` headings). That a note was pinned
/// is not taken over: a file can't decide what goes with every message.
pub fn from_markdown(text: &str) -> Result<Vec<Parsed>, String> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    if let Some(mark) = text.lines().find(|l| l.starts_with(FILE_LEAD))
        && mark.trim() != FILE_MARK
    {
        return Err(
            "That file was exported by a newer version of Observatory, so nothing was imported."
                .to_owned(),
        );
    }
    let mut out: Vec<Parsed> = Vec::new();
    let mut just_started = false;
    for line in text.lines() {
        if let Some(title) = line.strip_prefix(HEADING) {
            out.push(Parsed {
                title: title.trim().to_owned(),
                body: String::new(),
            });
            just_started = true;
            continue;
        }
        let Some(note) = out.last_mut() else {
            continue; // what stands before the first heading
        };
        if std::mem::take(&mut just_started) && line.starts_with(NOTE_LEAD) {
            continue;
        }
        note.body.push_str(unescape(line));
        note.body.push('\n');
    }
    if out.is_empty() {
        return Err("No notes were found in that file. Each one starts with a line such as “## Title”, with its text below.".to_owned());
    }
    Ok(out)
}
