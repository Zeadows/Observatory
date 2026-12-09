//! What the log may say (D19, review 03 F10/R11). Everything written to the log, and every line
//! of a diagnostics export, goes through [`Redactor`]:
//!
//! - **Paths** under the owner's folders become aliases: `%TEMP%`, `%LOCALAPPDATA%`,
//!   `%APPDATA%`, `%USERPROFILE%` (longest folder first, case-insensitive, `\` or `/`, with or
//!   without a `\\?\` prefix), so a log never names the Windows account.
//! - **Credentials** never survive: `Authorization: …`, `Bearer …` and `token=`, `password=`,
//!   `api_key=`, `secret=` values become `<redacted>`, in every mode.
//! - In **free text** (error messages, panics), unless verbose logging is on: what follows an
//!   alias is cut (`%USERPROFILE%\…`), any other absolute path becomes `<path>`, and a
//!   `/name` (a skill or command the owner typed) becomes `/<skill>`. That keeps the folder
//!   layout and project names out of a log someone shares.
//!
//! Callers never pass message text, prompts or file contents in the first place; redaction is the
//! second line of defence, not the first.

use std::path::{Path, PathBuf};

/// The aliases, in the order a folder is tried when two have the same length.
const ALIASES: [(&str, &str); 5] = [
    ("TEMP", "%TEMP%"),
    ("TMP", "%TEMP%"),
    ("LOCALAPPDATA", "%LOCALAPPDATA%"),
    ("APPDATA", "%APPDATA%"),
    ("USERPROFILE", "%USERPROFILE%"),
];

/// S9, Linux (and other Unix systems): the home folder (`$HOME`) is the one alias, written `~`.
/// Everything a log names there (the data folder `~/.local/share/com.zead.observatory`, the
/// models folder `~/.ollama/models`) is under it; `/tmp` names no account.
#[cfg(not(windows))]
const UNIX_ALIASES: [(&str, &str); 1] = [("HOME", "~")];

/// The alias for the home folder on Unix systems.
pub const HOME_ALIAS: &str = "~";

/// Every alias a log line may start a path with (free text keeps the alias and cuts the rest).
fn alias_tokens() -> impl Iterator<Item = &'static str> {
    let unix: &[&str] = if cfg!(windows) { &[] } else { &[HOME_ALIAS] };
    ALIASES.iter().map(|(_, a)| *a).chain(unix.iter().copied())
}

/// Whether `text` starts with an alias (so it names one of the owner's folders).
fn is_aliased(text: &str) -> bool {
    text.starts_with('%') || (!cfg!(windows) && text.starts_with(HOME_ALIAS))
}

/// Keys whose value is always replaced by `<redacted>` (`key=value` or `key: value`).
const SECRET_KEYS: [&str; 7] = [
    "authorization",
    "token",
    "access_token",
    "password",
    "api_key",
    "apikey",
    "secret",
];

pub const REDACTED: &str = "<redacted>";
pub const PATH: &str = "<path>";
pub const SKILL: &str = "/<skill>";

struct Root {
    /// Lower case, `\` separators, no trailing separator, no `\\?\`.
    chars: Vec<char>,
    alias: &'static str,
}

/// Replaces the owner's folders with aliases and strips secrets; see the module notes.
pub struct Redactor {
    roots: Vec<Root>,
}

fn lower(c: char) -> char {
    let mut it = c.to_lowercase();
    match (it.next(), it.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

fn norm(c: char) -> char {
    if c == '/' { '\\' } else { lower(c) }
}

/// A character that continues a file or folder name (so `C:\Users\sam` is not a prefix of
/// `C:\Users\samuel`).
fn name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '~' | '$' | '\'')
}

/// Where a path or `/name` may begin: the start, white space, or an opening quote or bracket.
fn starts_token(prev: Option<char>) -> bool {
    prev.is_none_or(|p| {
        p.is_whitespace() || matches!(p, '"' | '\'' | '`' | '(' | '<' | '[' | '=' | ',' | ';')
    })
}

impl Redactor {
    /// The owner's folders from the environment (`USERPROFILE`, `APPDATA`, `LOCALAPPDATA`,
    /// `TEMP`, `TMP`; on Linux `HOME`).
    pub fn from_env() -> Self {
        #[cfg(windows)]
        let aliases = &ALIASES;
        #[cfg(not(windows))]
        let aliases = &UNIX_ALIASES;
        Self::with_roots(
            aliases
                .iter()
                .filter_map(|(var, alias)| Some((PathBuf::from(std::env::var_os(var)?), *alias))),
        )
    }

    /// Explicit folders, for tests.
    pub fn with_roots(roots: impl IntoIterator<Item = (PathBuf, &'static str)>) -> Self {
        let mut list: Vec<Root> = Vec::new();
        for (path, alias) in roots {
            let text = path.to_string_lossy().into_owned();
            let text = text
                .strip_prefix(r"\\?\")
                .or_else(|| text.strip_prefix("//?/"))
                .unwrap_or(&text);
            let chars: Vec<char> = text.chars().map(norm).collect();
            let mut chars = chars;
            while chars.last() == Some(&'\\') {
                chars.pop();
            }
            // Never alias a whole drive or a relative folder. On Unix systems a folder is
            // absolute when it starts with `/` (stored here as `\`); `/` alone and one-letter
            // folders are never aliased.
            let drive = chars.len() >= 4 && chars.get(1) == Some(&':');
            let unix = !cfg!(windows) && chars.len() >= 3 && chars.first() == Some(&'\\');
            if !drive && !unix {
                continue;
            }
            if !list.iter().any(|r| r.chars == chars) {
                list.push(Root { chars, alias });
            }
        }
        // Longest first, so %TEMP% wins over %LOCALAPPDATA% wins over %USERPROFILE%.
        list.sort_by_key(|r| std::cmp::Reverse(r.chars.len()));
        Self { roots: list }
    }

    /// The alias and the number of characters it replaces, when a known folder starts at `i`.
    fn root_at(&self, s: &[char], i: usize) -> Option<(&'static str, usize)> {
        if i > 0 && s[i - 1].is_alphanumeric() {
            return None;
        }
        let rest = &s[i..];
        let skip = [r"\\?\", "//?/", r"\??\"]
            .iter()
            .find(|p| rest.iter().take(4).copied().eq(p.chars()))
            .map_or(0, |_| 4);
        let rest = &rest[skip..];
        for root in &self.roots {
            let n = root.chars.len();
            if rest.len() < n
                || !rest[..n]
                    .iter()
                    .zip(&root.chars)
                    .all(|(c, r)| norm(*c) == *r)
            {
                continue;
            }
            if rest.get(n).is_some_and(|c| name_char(*c)) {
                continue;
            }
            return Some((root.alias, skip + n));
        }
        None
    }

    /// Every known folder replaced by its alias; nothing else changed.
    pub fn alias_paths(&self, text: &str) -> String {
        let s: Vec<char> = text.chars().collect();
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while i < s.len() {
            if let Some((alias, n)) = self.root_at(&s, i) {
                out.push_str(alias);
                i += n;
            } else {
                out.push(s[i]);
                i += 1;
            }
        }
        out
    }

    /// A path chosen by the code (the data folder, the log folder): its alias form, or
    /// `<path>` when it is under none of the owner's known folders (unless `verbose`).
    pub fn path(&self, path: &Path, verbose: bool) -> String {
        let text = path.display().to_string();
        let aliased = self.alias_paths(&text);
        if is_aliased(&aliased) || verbose {
            redact_secrets(&aliased)
        } else {
            PATH.to_owned()
        }
    }

    /// Free text (an error message, a panic): aliases and no secrets always; unless `verbose`,
    /// also no path tails, no other absolute paths and no `/names`.
    pub fn text(&self, text: &str, verbose: bool) -> String {
        let s = redact_secrets(&self.alias_paths(text));
        if verbose {
            s
        } else {
            skill_names(&collapse_paths(&s))
        }
    }
}

// ---- Credentials ---------------------------------------------------------------------------

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `Authorization: x`, `Bearer x` and `token=x` style values become `<redacted>`.
pub fn redact_secrets(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0; // bytes of `text` already handled
    let mut i = 0;
    while i < bytes.len() {
        if i > 0 && is_word(bytes[i - 1]) || !text.is_char_boundary(i) {
            i += 1;
            continue;
        }
        // `Bearer <token>`
        if lower[i..].starts_with("bearer ") {
            let start = i + "bearer ".len();
            let end = value_end(text, start, false);
            if end > start {
                out.push_str(&text[copied..start]);
                out.push_str(REDACTED);
                copied = end;
                i = end;
                continue;
            }
        }
        if let Some(key) = SECRET_KEYS.iter().find(|k| {
            lower[i..].starts_with(*k) && !bytes.get(i + k.len()).is_some_and(|b| is_word(*b))
        }) {
            let mut j = i + key.len();
            while bytes.get(j) == Some(&b' ') {
                j += 1;
            }
            if matches!(bytes.get(j), Some(b':' | b'=')) {
                j += 1;
                while bytes.get(j) == Some(&b' ') {
                    j += 1;
                }
                // An Authorization header runs to the end of its line or quote.
                let end = value_end(text, j, *key == "authorization");
                out.push_str(&text[copied..j]);
                out.push_str(REDACTED);
                copied = end;
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[copied..]);
    out
}

/// Where a secret value starting at `start` ends. A quoted value ends at its quote.
fn value_end(text: &str, start: usize, to_line_end: bool) -> usize {
    let rest = &text[start..];
    if let Some(q @ ('"' | '\'')) = rest.chars().next() {
        return rest[1..].find(q).map_or(text.len(), |k| start + 1 + k + 1);
    }
    let stop = |c: char| {
        c == '\n'
            || c == '\r'
            || c == '"'
            || c == ','
            || c == ';'
            || (!to_line_end && c.is_whitespace())
    };
    rest.find(stop).map_or(text.len(), |k| start + k)
}

// ---- Paths in free text --------------------------------------------------------------------

/// Characters that always end a path inside a sentence.
fn path_stop(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '"' | '\'' | '`' | '<' | '>' | '|' | ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}'
        )
}

/// Whether the word after a space still belongs to the path before it ("My Project\src",
/// "notes final.txt", "Secret Plan", "Q3 2026"). Folder names are usually capitalised or
/// numbered, error wording is not; when unsure the word is cut (the safe side).
fn continues_path(word: &[char]) -> bool {
    if word.is_empty() {
        return false;
    }
    if word.iter().any(|c| *c == '\\' || *c == '/') {
        return true;
    }
    if word[0].is_uppercase() || word[0].is_ascii_digit() {
        return true;
    }
    let w: String = word.iter().collect();
    let w = w.trim_end_matches(['.', ':']);
    match w.rsplit_once('.') {
        Some((stem, ext)) => {
            !stem.is_empty()
                && (1..=5).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
        }
        None => false,
    }
}

/// The end of a path whose first character is at `i`.
fn path_end(s: &[char], mut i: usize) -> usize {
    while i < s.len() {
        let c = s[i];
        if path_stop(c) {
            break;
        }
        if c == ':' && s.get(i + 1).is_none_or(|n| n.is_whitespace()) {
            break;
        }
        if c.is_whitespace() {
            let start = i + 1;
            let mut k = start;
            while k < s.len() && !s[k].is_whitespace() && !path_stop(s[k]) {
                k += 1;
            }
            if c == ' ' && continues_path(&s[start..k]) {
                i = k;
                continue;
            }
            break;
        }
        i += 1;
    }
    // A sentence's full stop is not part of the path.
    while i > 0 && s[i - 1] == '.' {
        i -= 1;
    }
    i
}

/// `%ALIAS%\rest` → `%ALIAS%\…`; `C:\x`, `\\host\share`, `\\?\…` → `<path>`.
fn collapse_paths(text: &str) -> String {
    let s: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < s.len() {
        let prev = i.checked_sub(1).map(|p| s[p]);
        let boundary = prev.is_none_or(|p| {
            !(p.is_alphanumeric() || matches!(p, '%' | '/' | '\\' | ':' | '_' | '-' | '.'))
        });
        if boundary {
            // %ALIAS%\… (and, on Linux, ~/…)
            if (s[i] == '%' || (!cfg!(windows) && s[i] == '~'))
                && let Some(alias) =
                    alias_tokens().find(|a| s[i..].iter().take(a.len()).copied().eq(a.chars()))
            {
                let after = i + alias.chars().count();
                out.push_str(alias);
                if matches!(s.get(after), Some('\\' | '/')) {
                    let end = path_end(&s, after + 1);
                    if end > after + 1 {
                        out.push(s[after]);
                        out.push('…');
                    }
                    i = end.max(after);
                } else {
                    i = after;
                }
                continue;
            }
            // C:\ or C:/
            if s[i].is_ascii_alphabetic()
                && s.get(i + 1) == Some(&':')
                && matches!(s.get(i + 2), Some('\\' | '/'))
            {
                out.push_str(PATH);
                i = path_end(&s, i + 3);
                continue;
            }
            // \\host\share, \\?\C:\…
            if s[i] == '\\'
                && s.get(i + 1) == Some(&'\\')
                && s.get(i + 2)
                    .is_some_and(|c| c.is_alphanumeric() || *c == '?' || *c == '.')
            {
                out.push_str(PATH);
                i = path_end(&s, i + 2);
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

/// `/name` (a skill or a slash command the owner typed) → `/<skill>`; `/a/b` → `<path>`.
fn skill_names(text: &str) -> String {
    let s: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == '/' && starts_token(i.checked_sub(1).map(|p| s[p])) {
            let mut k = i + 1;
            while k < s.len() && (s[k].is_alphanumeric() || matches!(s[k], '_' | '-' | '.')) {
                k += 1;
            }
            if k > i + 1 {
                if matches!(s.get(k), Some('/' | '\\')) {
                    out.push_str(PATH);
                    i = path_end(&s, k);
                } else {
                    // A sentence's full stop stays.
                    let mut end = k;
                    while end > i + 1 && s[end - 1] == '.' {
                        end -= 1;
                    }
                    out.push_str(SKILL);
                    i = end;
                }
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

// ---- The page's errors ---------------------------------------------------------------------

/// What is kept of an error the page caught: its type (`TypeError`, `rejection`) and the first
/// script location (`chat/stream.js:104`), never its message (which can quote content).
pub fn ui_error_summary(message: &str) -> (String, String) {
    let mut text = message.trim_start();
    let mut kind = String::new();
    if let Some(rest) = text.strip_prefix("Unhandled rejection:") {
        kind.push_str("rejection/");
        text = rest.trim_start();
    }
    let text = text.strip_prefix("Uncaught ").unwrap_or(text);
    let ident: String = text
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$')
        .take(40)
        .collect();
    if !ident.is_empty() && (ident.ends_with("Error") || ident.ends_with("Exception")) {
        kind.push_str(&ident);
    } else {
        kind.push_str("unknown");
    }
    (
        kind,
        script_location(message).unwrap_or_else(|| "-".to_owned()),
    )
}

/// The first `<dir>/<file>.js:<line>` in a stack or message, with only its last two parts.
fn script_location(message: &str) -> Option<String> {
    let s: Vec<char> = message.chars().collect();
    let mut i = 0;
    while i + 3 < s.len() {
        let ext = if s[i..].starts_with(&['.', 'j', 's', ':']) {
            3
        } else if s[i..].starts_with(&['.', 'm', 'j', 's', ':']) {
            4
        } else {
            i += 1;
            continue;
        };
        let mut start = i;
        while start > 0
            && (s[start - 1].is_ascii_alphanumeric()
                || matches!(s[start - 1], '_' | '-' | '.' | '/'))
        {
            start -= 1;
        }
        let colon = i + ext;
        let mut end = colon + 1;
        while end < s.len() && s[end].is_ascii_digit() {
            end += 1;
        }
        if end > colon + 1 && start < i {
            let file: String = s[start..colon].iter().collect();
            let parts: Vec<&str> = file.split('/').filter(|p| !p.is_empty()).collect();
            let short = parts[parts.len().saturating_sub(2)..].join("/");
            let line: String = s[colon + 1..end].iter().collect();
            return Some(format!("{short}:{line}"));
        }
        i += 1;
    }
    None
}

/// A short, stable code for an error text (FNV-1a over the text without its digits), so the
/// same failure can be counted without reading its text.
pub fn error_code(command: &str, text: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in command
        .bytes()
        .chain(*b":")
        .chain(text.bytes().filter(|b| !b.is_ascii_digit()))
    {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{h:08x}")
}
