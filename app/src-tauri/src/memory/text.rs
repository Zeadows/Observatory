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

/// Checks a note's text. The error is for a person or the model alike.
pub fn check(title: &str, body: &str) -> Result<Draft, String> {
    let title = title.trim();
    let body = body.replace("\r\n", "\n").replace('\r', "\n");
    let body = body.trim();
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
const TOKEN_LEADS: [&str; 12] = [
    "ghp_",
    "gho_",
    "ghs_",
    "github_pat_",
    "glpat-",
    "hf_",
    "sk-",
    "sk_live_",
    "xoxb-",
    "xoxp-",
    "AKIA",
    "AIza",
];

/// Whether a private key or a well-known access token stands in the text by itself. The log's
/// patterns need a name in front of the value ("token: …"); a note is kept and sent again and
/// again, so the bare value counts here too.
fn holds_token(text: &str) -> bool {
    text.contains("PRIVATE KEY-----")
        || text
            .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-')))
            .any(|word| {
                TOKEN_LEADS.iter().any(|lead| {
                    word.strip_prefix(lead).is_some_and(|rest| {
                        rest.len() >= 16 && rest.contains(|c: char| c.is_ascii_digit())
                    })
                })
            })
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
    pub pinned: bool,
}

/// Reads an exported file (or one written by hand with `## ` headings).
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
                pinned: false,
            });
            just_started = true;
            continue;
        }
        let Some(note) = out.last_mut() else {
            continue; // what stands before the first heading
        };
        if std::mem::take(&mut just_started)
            && let Some(facts) = line.strip_prefix(NOTE_LEAD)
        {
            note.pinned = facts.starts_with("pinned;");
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
