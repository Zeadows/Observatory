//! H2: a small line diff of our own (no crate), for the change cards, the request record and
//! the model's short results.
//!
//! The common first and last lines are set aside, then the lines in between are matched with a
//! longest-common-subsequence table. Edits are local, so the middle is small; when it isn't
//! (more than [`MAX_CELLS`] table cells), the whole middle is shown as removed and added, which
//! is still a correct diff, only a less tidy one.
//!
//! The output is a unified diff (`@@ -a,b +c,d @@`, then lines starting with ` `, `-` or `+`)
//! with [`CONTEXT`] unchanged lines around each change, cut at [`MAX_LINES`] lines.

use serde_json::{Value, json};

/// Unchanged lines shown around each change.
pub const CONTEXT: usize = 3;
/// The most diff lines kept (the counts of added and removed lines are always exact).
pub const MAX_LINES: usize = 400;
/// The longest line kept in a diff (characters); longer ones are cut with "…".
pub const MAX_LINE_CHARS: usize = 400;
/// The largest LCS table (cells) before the middle is shown as one block.
pub const MAX_CELLS: usize = 4_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Same,
    Del,
    Add,
}

/// The lines of a text, without their line ends (`\r\n` or `\n`). An empty text has none, and a
/// final line end does not start another line.
pub fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n')
        .map(|line| {
            line.strip_suffix("\r\n")
                .or_else(|| line.strip_suffix('\n'))
                .unwrap_or(line)
        })
        .collect()
}

/// The edit script from `a` to `b`: each line of both, in order, marked same, removed or added.
fn script(a: &[&str], b: &[&str]) -> Vec<(Op, usize, usize)> {
    let mut pre = 0;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf]
    {
        suf += 1;
    }
    let (am, bm) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let mut out: Vec<(Op, usize, usize)> = (0..pre).map(|i| (Op::Same, i, i)).collect();
    let (n, m) = (am.len(), bm.len());
    if n.saturating_mul(m) > MAX_CELLS || n == 0 || m == 0 {
        out.extend((0..n).map(|i| (Op::Del, pre + i, pre)));
        out.extend((0..m).map(|j| (Op::Add, pre + n, pre + j)));
    } else {
        // lcs[i][j]: the longest common subsequence of am[i..] and bm[j..].
        let w = m + 1;
        let mut lcs = vec![0u32; (n + 1) * w];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i * w + j] = if am[i] == bm[j] {
                    lcs[(i + 1) * w + j + 1] + 1
                } else {
                    lcs[(i + 1) * w + j].max(lcs[i * w + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && am[i] == bm[j] {
                out.push((Op::Same, pre + i, pre + j));
                i += 1;
                j += 1;
            } else if i < n && (j == m || lcs[(i + 1) * w + j] >= lcs[i * w + j + 1]) {
                // Removed lines first, as unified diffs show them.
                out.push((Op::Del, pre + i, pre + j));
                i += 1;
            } else {
                out.push((Op::Add, pre + i, pre + j));
                j += 1;
            }
        }
    }
    let (sa, sb) = (a.len() - suf, b.len() - suf);
    out.extend((0..suf).map(|k| (Op::Same, sa + k, sb + k)));
    out
}

fn display_line(line: &str, truncated: &mut bool) -> String {
    let mut chars = line.chars().peekable();
    let mut shown = String::new();
    let mut width = 0;
    while let Some(c) = chars.next() {
        let escape = c.is_control()
            || matches!(c,
                '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}'
            );
        let escaped = escape.then(|| format!("⟨U+{:04X}⟩", u32::from(c)));
        let len = escaped.as_ref().map_or(1, |s| s.chars().count());
        if width + len + usize::from(chars.peek().is_some()) > MAX_LINE_CHARS {
            shown.push('…');
            *truncated = true;
            break;
        }
        width += len;
        match escaped {
            Some(s) => shown.push_str(&s),
            None => shown.push(c),
        }
    }
    shown
}

fn line_endings(text: &str) -> &'static str {
    let mut lf = false;
    let mut crlf = false;
    for line in text.split_inclusive('\n') {
        crlf |= line.ends_with("\r\n");
        lf |= line.ends_with('\n') && !line.ends_with("\r\n");
    }
    match (lf, crlf) {
        (true, true) => "mixed LF and CRLF",
        (true, false) => "LF",
        (false, true) => "CRLF",
        (false, false) => "no line endings",
    }
}

/// A diff between two texts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    /// The unified diff (without file headers), at most [`MAX_LINES`] lines.
    pub text: String,
    pub added: usize,
    pub removed: usize,
    /// Some diff content was left out of `text` (the counts are still exact).
    pub truncated: bool,
    /// The first changed line in the new text (1-based), if any line changed.
    pub first_line: Option<usize>,
}

impl Diff {
    pub fn to_json(&self) -> Value {
        json!({
            "text": self.text,
            "added": self.added,
            "removed": self.removed,
            "truncated": self.truncated,
        })
    }
}

/// The unified diff from `old` to `new`.
pub fn diff(old: &str, new: &str) -> Diff {
    let a = lines(old);
    let b = lines(new);
    let ops = script(&a, &b);
    let added = ops.iter().filter(|o| o.0 == Op::Add).count();
    let removed = ops.iter().filter(|o| o.0 == Op::Del).count();
    let first_line = ops
        .iter()
        .find(|o| o.0 != Op::Same)
        .map(|o| (o.2 + 1).min(b.len().max(1)));
    // Group the changes into hunks with CONTEXT lines around them.
    let changed: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, o)| o.0 != Op::Same)
        .map(|(k, _)| k)
        .collect();
    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for k in changed {
        let from = k.saturating_sub(CONTEXT);
        let to = (k + CONTEXT + 1).min(ops.len());
        match hunks.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => hunks.push((from, to)),
        }
    }
    let mut out: Vec<String> = Vec::new();
    let mut truncated = false;
    let (old_ends, new_ends) = (line_endings(old), line_endings(new));
    if old_ends != new_ends
        && (!old.is_empty() && !new.is_empty()
            || new_ends.contains("CRLF")
            || old_ends.contains("CRLF"))
    {
        out.push(format!(
            "\\ Line endings change from {old_ends} to {new_ends}."
        ));
    } else if old_ends == "mixed LF and CRLF"
        && old
            .split_inclusive('\n')
            .map(|l| l.ends_with("\r\n"))
            .ne(new.split_inclusive('\n').map(|l| l.ends_with("\r\n")))
    {
        out.push("\\ The pattern of LF and CRLF line endings changes.".to_owned());
    }
    if !old.is_empty() && !new.is_empty() && old.ends_with('\n') != new.ends_with('\n') {
        out.push(if new.ends_with('\n') {
            "\\ Adds the final newline.".to_owned()
        } else {
            "\\ Removes the final newline.".to_owned()
        });
    }
    'hunks: for (from, to) in hunks {
        if out.len() + 1 >= MAX_LINES {
            truncated = true;
            break;
        }
        let part = &ops[from..to];
        let a_start = part.first().map_or(0, |o| o.1);
        let b_start = part.first().map_or(0, |o| o.2);
        let a_len = part.iter().filter(|o| o.0 != Op::Add).count();
        let b_len = part.iter().filter(|o| o.0 != Op::Del).count();
        let start = |s: usize, len: usize| if len == 0 { s } else { s + 1 };
        out.push(format!(
            "@@ -{},{a_len} +{},{b_len} @@",
            start(a_start, a_len),
            start(b_start, b_len)
        ));
        for (op, i, j) in part {
            if out.len() >= MAX_LINES {
                truncated = true;
                break 'hunks;
            }
            let (prefix, line) = match op {
                Op::Same => (' ', a[*i]),
                Op::Del => ('-', a[*i]),
                Op::Add => ('+', b[*j]),
            };
            out.push(format!("{prefix}{}", display_line(line, &mut truncated)));
        }
    }
    Diff {
        text: out.join("\n"),
        added,
        removed,
        truncated,
        first_line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_split_without_line_ends() {
        assert_eq!(lines(""), Vec::<&str>::new());
        assert_eq!(lines("a"), vec!["a"]);
        assert_eq!(lines("a\n"), vec!["a"]);
        assert_eq!(lines("a\r\nb\r\n"), vec!["a", "b"]);
        assert_eq!(lines("a\n\nb"), vec!["a", "", "b"]);
    }

    #[test]
    fn no_change_is_an_empty_diff() {
        let d = diff("a\nb\n", "a\nb\n");
        assert_eq!((d.added, d.removed, d.text.as_str()), (0, 0, ""));
        assert_eq!(d.first_line, None);
    }

    #[test]
    fn one_line_changed_in_the_middle() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        let new = "1\n2\n3\n4\nFIVE\n6\n7\n8\n9\n";
        let d = diff(old, new);
        assert_eq!((d.added, d.removed), (1, 1));
        assert_eq!(d.first_line, Some(5));
        assert_eq!(d.text, "@@ -2,7 +2,7 @@\n 2\n 3\n 4\n-5\n+FIVE\n 6\n 7\n 8");
    }

    #[test]
    fn a_new_file_is_all_added_and_a_removed_one_all_removed() {
        let d = diff("", "a\nb\n");
        assert_eq!(d.text, "@@ -0,0 +1,2 @@\n+a\n+b");
        let d = diff("a\nb\n", "");
        assert_eq!(d.text, "@@ -1,2 +0,0 @@\n-a\n-b");
    }

    #[test]
    fn separate_changes_make_separate_hunks() {
        let old: String = (1..=30).map(|n| format!("{n}\n")).collect();
        let new: String = (1..=30)
            .map(|n| match n {
                3 => "three\n".to_owned(),
                27 => "x\n".to_owned(),
                n => format!("{n}\n"),
            })
            .collect();
        let d = diff(&old, &new);
        assert_eq!(d.text.matches("@@ -").count(), 2, "{}", d.text);
        assert_eq!((d.added, d.removed), (2, 2));
    }

    #[test]
    fn insertions_keep_the_matching_lines() {
        let d = diff("a\nc\n", "a\nb\nc\n");
        assert_eq!(d.text, "@@ -1,2 +1,3 @@\n a\n+b\n c");
    }

    #[test]
    fn long_diffs_are_cut_but_counted() {
        let new: String = (0..1000).map(|n| format!("{n}\n")).collect();
        let d = diff("", &new);
        assert!(d.truncated);
        assert_eq!(d.added, 1000);
        assert_eq!(d.text.lines().count(), MAX_LINES);
    }

    #[test]
    fn crlf_and_lf_compare_by_their_text() {
        let d = diff("a\r\nb\r\n", "a\nb\n");
        assert_eq!((d.added, d.removed), (0, 0));
        assert_eq!(d.text, "\\ Line endings change from CRLF to LF.");
        let mixed = diff("a\r\nb\n", "a\nb\r\n");
        assert!(mixed.text.contains("pattern of LF and CRLF"));
    }

    #[test]
    fn final_newline_only_diffs_have_notes() {
        assert!(diff("a", "a\n").text.contains("Adds the final newline."));
        assert!(
            diff("a\nb\n", "a\nb")
                .text
                .contains("Removes the final newline.")
        );
    }

    #[test]
    fn control_and_formatting_characters_are_visible() {
        let d = diff("a\r", "a\t\u{202e}\u{2066}\u{200b}\u{feff}\0");
        assert_eq!(
            d.text,
            "@@ -1,1 +1,1 @@\n-a⟨U+000D⟩\n+a⟨U+0009⟩⟨U+202E⟩⟨U+2066⟩⟨U+200B⟩⟨U+FEFF⟩⟨U+0000⟩"
        );
        assert!(!d.truncated);
    }

    #[test]
    fn a_cut_line_flags_the_diff_as_truncated() {
        let d = diff("", &"a".repeat(MAX_LINE_CHARS + 1));
        assert!(d.truncated);
        assert!(d.text.ends_with('…'));
        assert_eq!(
            d.text.lines().last().unwrap().chars().count(),
            MAX_LINE_CHARS + 1
        );
        assert!(!diff("", &"a".repeat(MAX_LINE_CHARS)).truncated);
    }
}
