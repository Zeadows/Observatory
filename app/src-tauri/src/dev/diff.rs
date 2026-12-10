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
    if text.is_empty() {
        return Vec::new();
    }
    let body = text.strip_suffix('\n').unwrap_or(text);
    body.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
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

fn cut(line: &str) -> String {
    if line.chars().count() > MAX_LINE_CHARS {
        let mut s: String = line.chars().take(MAX_LINE_CHARS - 1).collect();
        s.push('…');
        s
    } else {
        line.to_owned()
    }
}

/// A diff between two texts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    /// The unified diff (without file headers), at most [`MAX_LINES`] lines.
    pub text: String,
    pub added: usize,
    pub removed: usize,
    /// Lines were left out of `text` (the counts are still exact).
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
    'hunks: for (from, to) in hunks {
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
            out.push(match op {
                Op::Same => format!(" {}", cut(a[*i])),
                Op::Del => format!("-{}", cut(a[*i])),
                Op::Add => format!("+{}", cut(b[*j])),
            });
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
        assert_eq!(
            d.text,
            "@@ -2,7 +2,7 @@\n 2\n 3\n 4\n-5\n+FIVE\n 6\n 7\n 8"
        );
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
    }
}
