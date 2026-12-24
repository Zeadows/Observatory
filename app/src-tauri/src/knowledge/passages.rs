//! Cutting a document into passages: at Markdown headings and PDF pages first, then between
//! paragraphs, then between lines, and inside a line only when the line itself is too long.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// About how long a passage gets, in characters (roughly 250 tokens of English).
pub const TARGET: usize = 1000;
/// A paragraph break this far in is used rather than filling the passage to the end.
const EARLY_BREAK: usize = 350;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Passage {
    pub text: String,
    /// The headings above it, outermost first (`Setup › Windows`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    /// The PDF page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// The first and last line in the file (a PDF has pages instead).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_line: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Markdown,
    /// Text from the page's PDF reader, with a `--- Page n ---` line before each page.
    Pdf,
}

impl Kind {
    /// For a file that is not a PDF, by its name.
    pub fn of_name(name: &str) -> Self {
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        match ext.as_deref() {
            Some("md" | "markdown" | "mdx") => Self::Markdown,
            _ => Self::Plain,
        }
    }
}

/// `--- Page 12 ---` as the page's PDF reader writes it (`attachfmt.js` `PdfCollector`).
fn page_marker(line: &str) -> Option<u32> {
    line.strip_prefix("--- Page ")?
        .strip_suffix(" ---")?
        .parse()
        .ok()
}

/// `(level, title)` of a `# Heading` line.
fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    let title = line.get(level..)?.strip_prefix(' ')?;
    let title = title.trim().trim_end_matches('#').trim_end();
    ((1..=6).contains(&level) && !title.is_empty()).then_some((level, title))
}

struct Line {
    number: u32,
    text: String,
    chars: usize,
    heading: bool,
}

struct Cutter {
    out: Vec<Passage>,
    buffer: VecDeque<Line>,
    chars: usize,
    headings: Vec<(usize, String)>,
    page: Option<u32>,
    pdf: bool,
    max: usize,
}

impl Cutter {
    fn full(&self) -> bool {
        self.out.len() >= self.max
    }

    /// Makes the first `lines` lines of the buffer a passage.
    fn flush(&mut self, lines: usize) {
        let taken: Vec<Line> = self.buffer.drain(..lines).collect();
        self.chars -= taken.iter().map(|l| l.chars + 1).sum::<usize>();
        let blank = |l: &&Line| l.text.trim().is_empty();
        let lead = taken.iter().take_while(blank).count();
        if lead == taken.len() || self.full() {
            return;
        }
        let tail = taken.iter().rev().take_while(blank).count();
        let kept = &taken[lead..taken.len() - tail];
        let path: Vec<&str> = self.headings.iter().map(|(_, t)| t.as_str()).collect();
        self.out.push(Passage {
            text: kept
                .iter()
                .map(|l| l.text.trim_end())
                .collect::<Vec<_>>()
                .join("\n"),
            heading: (!path.is_empty()).then(|| path.join(" › ")),
            page: self.page,
            line: (!self.pdf).then(|| kept[0].number),
            last_line: (!self.pdf).then(|| kept[kept.len() - 1].number),
        });
    }

    fn flush_all(&mut self) {
        self.flush(self.buffer.len());
    }

    fn push(&mut self, number: u32, text: &str, heading: bool) {
        let chars = text.chars().count();
        while self.chars + chars > TARGET && !self.buffer.is_empty() {
            // The last blank line that leaves a passage worth keeping, else everything so far.
            let mut before = 0;
            let mut cut = None;
            for (i, line) in self.buffer.iter().enumerate() {
                if line.text.trim().is_empty() && before >= EARLY_BREAK {
                    cut = Some(i + 1);
                }
                before += line.chars + 1;
            }
            self.flush(cut.unwrap_or(self.buffer.len()));
        }
        self.chars += chars + 1;
        self.buffer.push_back(Line {
            number,
            text: text.to_owned(),
            chars,
            heading,
        });
    }
}

/// Where to cut a line that is longer than a passage: after a sentence, else at a space.
fn long_line_cut(text: &str) -> usize {
    let end = text
        .char_indices()
        .nth(TARGET)
        .map_or(text.len(), |(i, _)| i);
    let head = &text[..end];
    let half = end / 2;
    let sentence = [". ", "? ", "! ", "。"]
        .iter()
        .filter_map(|s| head.rfind(s).map(|at| at + s.len()))
        .max()
        .filter(|at| *at > half);
    sentence
        .or_else(|| head.rfind(' ').map(|at| at + 1).filter(|at| *at > half))
        .unwrap_or(end)
}

/// The passages of `text`, at most `max` of them.
pub fn cut(text: &str, kind: Kind, max: usize) -> Vec<Passage> {
    let mut c = Cutter {
        out: Vec::new(),
        buffer: VecDeque::new(),
        chars: 0,
        headings: Vec::new(),
        page: None,
        pdf: kind == Kind::Pdf,
        max,
    };
    let mut fence: Option<char> = None;
    for (i, line) in text.lines().enumerate() {
        if c.full() {
            return c.out;
        }
        let number = u32::try_from(i + 1).unwrap_or(u32::MAX);
        if kind == Kind::Pdf
            && let Some(page) = page_marker(line)
        {
            c.flush_all();
            c.page = Some(page);
            continue;
        }
        let mut is_heading = false;
        if kind == Kind::Markdown {
            let start = line.trim_start();
            let mark = ['`', '~']
                .into_iter()
                .find(|m| start.chars().take_while(|c| c == m).count() >= 3);
            match (fence, mark) {
                (None, Some(m)) => fence = Some(m),
                (Some(open), Some(m)) if open == m => fence = None,
                _ => {}
            }
            if fence.is_none()
                && let Some((level, title)) = heading(line)
            {
                // Headings straight after each other stay together with the text below them.
                if c.buffer
                    .iter()
                    .any(|l| !l.heading && !l.text.trim().is_empty())
                {
                    c.flush_all();
                }
                c.headings.retain(|(l, _)| *l < level);
                c.headings.push((level, title.to_owned()));
                is_heading = true;
            }
        }
        let mut rest = line;
        while rest.chars().nth(TARGET).is_some() {
            let at = long_line_cut(rest);
            c.push(number, &rest[..at], is_heading);
            rest = &rest[at..];
        }
        c.push(number, rest, is_heading);
    }
    c.flush_all();
    c.out
}
