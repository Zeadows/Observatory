//! H2: the write tools (`write_file`, `edit_file`, `create_folder`, `move`, `delete`), their
//! checkpoints and undo.
//!
//! Every call is first **planned** ([`plan`]): the paths are checked with the same folder rules
//! as the read tools (inside an allowed folder, no links, junctions, device or stream names,
//! secrets or hidden items), the file is read through a checked handle and the change is worked
//! out as a diff, without touching the disk. The plan is what the ask card shows. Only after
//! the permission engine (and, when it asks, the owner) allowed it is it **applied** ([`apply`]):
//! the paths are checked again, the file must still be exactly what was planned (same SHA-256),
//! the old content and the step are written to the checkpoint store, and only then is the
//! change made, through checked handles (`dev/fsops.rs`).
//!
//! [`undo`] puts steps back, newest first, after checking each file is still exactly what the
//! step left (same SHA-256): a file changed since (by the owner, another program or a later
//! step) is never overwritten, and the reason is given.
//!
//! Nothing here decides whether a call may run: the permission engine does, before [`apply`].

use crate::chat::service::js_len;
use crate::dev::checkpoints::{CheckpointStore, Step, StepKind, Task, hash};
use crate::dev::diff::{self, Diff};
use crate::dev::fsops;
use crate::dev::policy::{
    Allowed, NewPlace, OpenFail, Place, Refused, check_handle, is_within, open_allowed, open_exact,
    resolve_place,
};
use crate::dev::tools::{fmt_size, js_slice, read_capped};
use crate::win_fs::{self, Opened};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::Seek;
use std::path::Path;

/// The write tools, in the order they are offered.
pub const WRITE_TOOLS: [&str; 5] = ["write_file", "edit_file", "create_folder", "move", "delete"];
/// The largest content `write_file` takes, and the largest `new_text`.
pub const CONTENT_MAX_BYTES: usize = 200 * 1024;
/// The largest file that is changed or deleted (its old content is kept as a checkpoint).
pub const CHANGE_MAX_BYTES: u64 = 2 * 1024 * 1024;
/// The largest file that is moved (it is hashed, so undo can check it).
pub const MOVE_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// The most folders one call creates on the way to a new file or folder.
pub const MAX_NEW_FOLDERS: usize = 8;
const AUTO_MOVE_FILE_LIMIT: usize = 20;
const MOVE_COUNT_ENTRIES: usize = 256;
pub fn is_write_tool(name: &str) -> bool {
    WRITE_TOOLS.contains(&name)
}

/// Tools the owner is always asked about, whatever the edit approval says: moving and deleting
/// (and, decided per call, overwriting a whole existing file with `write_file`).
pub fn always_confirmed(name: &str) -> bool {
    matches!(name, "move" | "delete")
}

/// The write tools as offered to Ollama. Our own words.
pub fn tool_definitions() -> Vec<Value> {
    let function = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "type": "function",
            "function": {
                "name": name,
                "description": description,
                "parameters": { "type": "object", "properties": properties, "required": required },
            },
        })
    };
    let path = json!({ "type": "string", "description": "File path (full, or relative to an allowed folder)" });
    vec![
        function(
            "write_file",
            "Create a file and missing folders. Use edit_file for existing files.",
            json!({ "path": path, "content": { "type": "string", "description": "The whole file" } }),
            &["path", "content"],
        ),
        function(
            "edit_file",
            "Replace old_text with new_text. Read first and match the exact text once by default.",
            json!({
                "path": path,
                "old_text": { "type": "string", "description": "Lines to replace, exactly as in the file" },
                "new_text": { "type": "string", "description": "What to put in their place" },
                "replace_all": { "type": "boolean", "description": "Replace every match. Optional." },
            }),
            &["path", "old_text", "new_text"],
        ),
        function(
            "create_folder",
            "Make a folder (and any missing folders above it).",
            json!({ "path": { "type": "string", "description": "Folder path" } }),
            &["path"],
        ),
        function(
            "move",
            "Move or rename a file or folder. The user is always asked first.",
            json!({
                "from": { "type": "string", "description": "What to move" },
                "to": { "type": "string", "description": "Its new path (must not exist yet)" },
            }),
            &["from", "to"],
        ),
        function(
            "delete",
            "Delete a file or an empty folder. The user is always asked first.",
            json!({ "path": path }),
            &["path"],
        ),
    ]
}

// ---- planning ---------------------------------------------------------------------------------

/// What [`apply`] does.
#[derive(Clone, Debug)]
enum Action {
    /// Replace an existing file's content (`before` is what it held when planned).
    Modify {
        place: Allowed,
        before_hash: String,
        new: Vec<u8>,
    },
    /// Create a new file, and any missing folders on the way.
    Create { place: NewPlace, new: Vec<u8> },
    /// Create a folder, and any missing folders on the way.
    Mkdir { place: NewPlace },
    /// Delete a file (with its hash) or an empty folder.
    Delete {
        place: Allowed,
        dir: bool,
        before_hash: Option<String>,
    },
    /// Move a file (with its hash) or folder.
    Move {
        from: Allowed,
        to: NewPlace,
        dir: bool,
        file_hash: Option<String>,
        files: Option<usize>,
    },
}

/// A change worked out but not made: what the ask card and the record show.
#[derive(Clone, Debug)]
pub struct Plan {
    pub tool: String,
    pub kind: &'static str,
    pub path: String,
    pub to: Option<String>,
    /// `write_file` replacing a whole existing file (always confirmed).
    pub overwrite: bool,
    /// The replacement spans most or all of an existing file.
    pub whole_file: bool,
    pub diff: Diff,
    /// Folders that will be made on the way.
    pub new_folders: Vec<String>,
    /// A note for the owner and the model (`edit_file` matched ignoring spaces).
    pub note: Option<String>,
    /// The short result the model gets once it is done.
    pub done_text: String,
    action: Action,
}

impl Plan {
    pub fn broad_move(&self) -> bool {
        matches!(self.action, Action::Move { files, .. } if move_needs_broad_approval(files))
    }

    /// The change as the ask card, the chip and the request record show it.
    pub fn to_json(&self) -> Value {
        json!({
            "kind": self.kind,
            "path": self.path,
            "to": self.to,
            "overwrite": self.overwrite,
            "newFolders": self.new_folders,
            "diff": self.diff.to_json(),
            "note": self.note,
        })
    }

    /// The chip's short text: "Edited app.py (+2 −1)".
    pub fn summary(&self) -> String {
        let name = |p: &str| {
            Path::new(p)
                .file_name()
                .map_or_else(|| p.to_owned(), |n| n.to_string_lossy().into_owned())
        };
        let counts = format!("(+{} −{})", self.diff.added, self.diff.removed);
        match (self.tool.as_str(), self.kind) {
            ("write_file", "create") => format!("Created {} {counts}", name(&self.path)),
            ("write_file", _) => format!("Replaced {} {counts}", name(&self.path)),
            ("edit_file", _) => format!("Edited {} {counts}", name(&self.path)),
            ("create_folder", _) => format!("Created folder {}", name(&self.path)),
            ("move", _) => format!(
                "Moved {} to {}",
                name(&self.path),
                name(self.to.as_deref().unwrap_or_default())
            ),
            _ => format!("Deleted {}", name(&self.path)),
        }
    }
}

/// Why a write tool refused, worded for the model (and the chip).
fn refusal(r: Refused) -> String {
    r.0.replace("so it is never read", "so it is never changed")
}

fn open_fail(e: OpenFail) -> String {
    match e {
        OpenFail::Refused(r) => refusal(r),
        OpenFail::Io(e) => format!("Could not do that: {e}"),
    }
}

fn text_arg<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    match args.get(key) {
        Some(Value::String(s)) => Ok(s),
        _ => Err(format!("Give \"{key}\" as text.")),
    }
}

/// A file's text, if it is UTF-8 (with or without a byte-order mark): `(bom, text)`.
fn utf8(bytes: &[u8]) -> Option<(bool, &str)> {
    let (bom, body) = match bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        Some(rest) => (true, rest),
        None => (false, bytes),
    };
    if body.contains(&0) {
        return None;
    }
    std::str::from_utf8(body).ok().map(|t| (bom, t))
}

fn with_bom(bom: bool, text: &str) -> Vec<u8> {
    let mut out = if bom {
        vec![0xEF, 0xBB, 0xBF]
    } else {
        Vec::new()
    };
    out.extend_from_slice(text.as_bytes());
    out
}

fn line_count(text: &str) -> usize {
    diff::lines(text).len()
}

/// Files shorter than this are always rewritten in one go, so a rewrite is not worth a note.
const WHOLE_FILE_MIN_LINES: usize = 8;

/// A replacement of most of a file that is long enough for a smaller edit to be possible.
fn is_whole_file(replaced_lines: usize, file_lines: usize) -> bool {
    file_lines >= WHOLE_FILE_MIN_LINES && replaced_lines * 5 >= file_lines * 4
}

/// An existing file, read through a checked handle for changing: one name only, not too big,
/// UTF-8 text.
fn read_for_change(place: &Allowed) -> Result<Vec<u8>, String> {
    let mut opened = open_allowed(place).map_err(open_fail)?;
    read_change_handle(&mut opened, &place.abs, CHANGE_MAX_BYTES)
}

fn read_change_handle(opened: &mut Opened, abs: &Path, limit: u64) -> Result<Vec<u8>, String> {
    if opened.dir {
        return Err(format!("{} is a folder, not a file.", abs.display()));
    }
    check_one_name(opened, abs)?;
    if opened.size > limit {
        return Err(too_big(abs, opened.size, limit));
    }
    opened
        .file
        .rewind()
        .map_err(|e| format!("Could not read {}: {e}", abs.display()))?;
    read_capped(opened, limit)
        .map_err(|e| format!("Could not read {}: {e}", abs.display()))?
        .ok_or_else(|| too_big(abs, limit + 1, limit))
}

fn check_one_name(opened: &Opened, abs: &Path) -> Result<(), String> {
    if opened.links == 1 {
        Ok(())
    } else {
        Err(format!(
            "Refused: {} is a hard link (it may be a file outside the allowed folders), so it is never changed.",
            abs.display()
        ))
    }
}

fn too_big(abs: &Path, size: u64, limit: u64) -> String {
    format!(
        "{} is too big to change here ({}; the limit is {}).",
        abs.display(),
        fmt_size(size),
        fmt_size(limit)
    )
}

/// The new folders on the way to a new item (all but the item itself, unless it is a folder).
fn new_folders(place: &NewPlace, item_is_folder: bool) -> Result<Vec<String>, String> {
    let names = if item_is_folder {
        &place.missing[..]
    } else {
        &place.missing[..place.missing.len().saturating_sub(1)]
    };
    if names.len() > MAX_NEW_FOLDERS {
        return Err(format!(
            "That needs {} new folders; at most {MAX_NEW_FOLDERS} are made in one call.",
            names.len()
        ));
    }
    let mut out = Vec::new();
    let mut cur = place.base.clone();
    for n in names {
        cur.push(n);
        out.push(cur.display().to_string());
    }
    Ok(out)
}

/// Works out a call to a write tool without changing anything. `Err` is the refusal the model
/// gets (nothing was changed).
pub fn plan(folders: &[String], name: &str, args: &Value) -> Result<Plan, String> {
    let empty = Map::new();
    let args = args.as_object().unwrap_or(&empty);
    match name {
        "write_file" => plan_write(folders, args),
        "edit_file" => plan_edit(folders, args),
        "create_folder" => plan_mkdir(folders, args),
        "move" => plan_move(folders, args),
        "delete" => plan_delete(folders, args),
        other => Err(format!(
            "Refused: there is no tool called {}.",
            js_slice(other, 40)
        )),
    }
}

fn plan_write(folders: &[String], args: &Map<String, Value>) -> Result<Plan, String> {
    let requested = text_arg(args, "path")?;
    let content = text_arg(args, "content")?;
    if content.len() > CONTENT_MAX_BYTES {
        return Err(format!(
            "The content is too big ({}; at most {} in one call). Write a smaller file.",
            fmt_size(content.len() as u64),
            fmt_size(CONTENT_MAX_BYTES as u64)
        ));
    }
    match resolve_place(folders, requested).map_err(refusal)? {
        Place::Existing(place) => {
            let before = read_for_change(&place)?;
            let Some((bom, old)) = utf8(&before) else {
                return Err(format!(
                    "{} is not UTF-8 text, so it can't be replaced here.",
                    place.abs.display()
                ));
            };
            let content = with_line_ends(content, old.contains("\r\n"));
            if old == content {
                return Err(format!(
                    "No change: {} already has exactly this content.",
                    place.abs.display()
                ));
            }
            let d = diff::diff(old, &content);
            let path = place.abs.display().to_string();
            Ok(Plan {
                tool: "write_file".into(),
                kind: "modify",
                done_text: format!(
                    "Replaced the whole of {path}: {} lines now (it had {}).",
                    line_count(&content),
                    line_count(old)
                ),
                path,
                to: None,
                overwrite: true,
                whole_file: is_whole_file(line_count(old), line_count(old)),
                diff: d,
                new_folders: Vec::new(),
                note: None,
                action: Action::Modify {
                    before_hash: hash(&before),
                    new: with_bom(bom, &content),
                    place,
                },
            })
        }
        Place::New(place) => {
            let folders_made = new_folders(&place, false)?;
            let path = place.abs.display().to_string();
            Ok(Plan {
                tool: "write_file".into(),
                kind: "create",
                done_text: format!("Created {path} ({} lines).", line_count(content)),
                path,
                to: None,
                overwrite: false,
                whole_file: false,
                diff: diff::diff("", content),
                new_folders: folders_made,
                note: None,
                action: Action::Create {
                    new: content.as_bytes().to_vec(),
                    place,
                },
            })
        }
    }
}

/// The line number (1-based) of a byte offset.
fn line_at(text: &str, offset: usize) -> usize {
    text[..offset].matches('\n').count() + 1
}

fn list_lines(lines: &[usize]) -> String {
    let shown: Vec<String> = lines.iter().take(6).map(usize::to_string).collect();
    let more = if lines.len() > 6 { ", …" } else { "" };
    format!("{}{more}", shown.join(", "))
}

/// Text with this file's line ends (`\r\n` when the file uses them).
fn with_line_ends(text: &str, crlf: bool) -> String {
    let lf = text.replace("\r\n", "\n");
    if crlf { lf.replace('\n', "\r\n") } else { lf }
}

fn check_edit_size(
    remaining: usize,
    count: usize,
    replacement: usize,
    limit: usize,
) -> Result<(), String> {
    if count.saturating_mul(replacement).saturating_add(remaining) > limit {
        return Err("The edited file would be too big. Make a smaller edit.".to_owned());
    }
    Ok(())
}

/// The result of matching `old_text`: the new file text, the first changed line, how many
/// places, and whether spaces were ignored.
struct Edited {
    text: String,
    first_line: usize,
    count: usize,
    fuzzy: bool,
}

/// Replaces `old` with `new` in `text`: exactly, or else line by line ignoring the spaces at the
/// start and end of each line (re-indenting `new` to the file's indentation).
fn find_edit(
    text: &str,
    old: &str,
    new: &str,
    all: bool,
    shown: &str,
    limit: usize,
) -> Result<Edited, String> {
    let mut matches = text.match_indices(old);
    let first = matches.next();
    let count = usize::from(first.is_some()) + matches.count();
    if let Some((at, _)) = first
        && (count == 1 || all)
    {
        check_edit_size(text.len() - count * old.len(), count, new.len(), limit)?;
        return Ok(Edited {
            first_line: line_at(text, at),
            count,
            text: text.replace(old, new),
            fuzzy: false,
        });
    }
    if count > 1 {
        let lines: Vec<usize> = text
            .match_indices(old)
            .take(7)
            .map(|(i, _)| line_at(text, i))
            .collect();
        return Err(format!(
            "old_text matches {} places in {shown} (lines {}). Add a few lines around it so it \
             matches once, or set replace_all to true to change every one.",
            count,
            list_lines(&lines)
        ));
    }
    // Line by line, ignoring the spaces at both ends of each line.
    let want: Vec<&str> = {
        let all_lines: Vec<&str> = old.split('\n').map(|l| l.trim_end_matches('\r')).collect();
        let start = all_lines.iter().position(|l| !l.trim().is_empty());
        let end = all_lines.iter().rposition(|l| !l.trim().is_empty());
        match (start, end) {
            (Some(s), Some(e)) => all_lines[s..=e].to_vec(),
            _ => Vec::new(),
        }
    };
    // (start byte, end byte without the line end) of each line of the file.
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    for piece in text.split_inclusive('\n') {
        let body = piece.trim_end_matches('\n').trim_end_matches('\r');
        spans.push((at, at + body.len()));
        at += piece.len();
    }
    let mut hits: Vec<usize> = Vec::new();
    if !want.is_empty() && want.len() <= spans.len() {
        for s in 0..=spans.len() - want.len() {
            let fits = want
                .iter()
                .enumerate()
                .all(|(k, w)| text[spans[s + k].0..spans[s + k].1].trim() == w.trim());
            if fits {
                hits.push(s);
            }
        }
    }
    match hits.len() {
        1 => {
            let s = hits[0];
            let (from, to) = (spans[s].0, spans[s + want.len() - 1].1);
            // Each indentation the model used, mapped to the file's own on the same line, so the
            // new lines get the file's indentation (a model often drops or changes spaces).
            let indent_of = |l: &str| l.len() - l.trim_start().len();
            let mut indents: Vec<(&str, &str)> = Vec::new();
            for (k, w) in want.iter().enumerate() {
                let line = &text[spans[s + k].0..spans[s + k].1];
                if w.trim().is_empty() {
                    continue;
                }
                let pair = (&w[..indent_of(w)], &line[..indent_of(line)]);
                if !indents.iter().any(|(o, _)| *o == pair.0) {
                    indents.push(pair);
                }
            }
            let body = new
                .strip_suffix("\r\n")
                .or_else(|| new.strip_suffix('\n'))
                .unwrap_or(new);
            let remaining = text.len() - (to - from);
            let mut out = String::new();
            out.push_str(&text[..from]);
            let mut body_len = 0;
            for line in body.split_inclusive('\n') {
                let ind = &line[..indent_of(line)];
                // The longest known indentation this line starts with.
                let best = indents
                    .iter()
                    .filter(|(o, _)| ind.starts_with(o))
                    .max_by_key(|(o, _)| o.len());
                let (indent, rest) = match best {
                    Some((o, f)) if !line.trim().is_empty() => (*f, &line[o.len()..]),
                    _ => ("", line),
                };
                body_len += indent.len() + rest.len();
                check_edit_size(remaining, 1, body_len, limit)?;
                out.push_str(indent);
                out.push_str(rest);
            }
            check_edit_size(remaining, 1, body_len, limit)?;
            out.push_str(&text[to..]);
            Ok(Edited {
                text: out,
                first_line: s + 1,
                count: 1,
                fuzzy: true,
            })
        }
        0 => {
            let mut msg = format!(
                "old_text was not found in {shown}. Read the file again with read_file and copy \
                 the lines exactly, spaces included."
            );
            if let Some(first) = want.first().map(|l| l.trim()).filter(|l| !l.is_empty())
                && let Some(n) = spans.iter().position(|(a, b)| text[*a..*b].trim() == first)
            {
                msg.push_str(&format!(
                    " Its first line is line {} of the file; a later line differs.",
                    n + 1
                ));
            }
            Err(msg)
        }
        n => {
            let lines: Vec<usize> = hits.iter().map(|s| s + 1).collect();
            let why = if all {
                " replace_all needs exact matches."
            } else {
                ""
            };
            Err(format!(
                "old_text matches {n} places in {shown} when spaces are ignored (lines {}).{why} \
                 Add a few lines around it so it matches once.",
                list_lines(&lines)
            ))
        }
    }
}

fn plan_edit(folders: &[String], args: &Map<String, Value>) -> Result<Plan, String> {
    let requested = text_arg(args, "path")?;
    let old = text_arg(args, "old_text")?;
    let new = text_arg(args, "new_text")?;
    let all = args.get("replace_all").and_then(Value::as_bool) == Some(true);
    if old.is_empty() {
        return Err(
            "old_text is empty. Copy the lines to change from the file; to make a new file use write_file."
                .to_owned(),
        );
    }
    if old == new {
        return Err("old_text and new_text are the same, so nothing would change.".to_owned());
    }
    if new.len() > CONTENT_MAX_BYTES {
        return Err(format!(
            "new_text is too big (at most {} in one call).",
            fmt_size(CONTENT_MAX_BYTES as u64)
        ));
    }
    let place = match resolve_place(folders, requested).map_err(refusal)? {
        Place::Existing(p) => p,
        Place::New(p) => {
            return Err(format!(
                "Not found: {}. To make a new file use write_file.",
                p.abs.display()
            ));
        }
    };
    let before = read_for_change(&place)?;
    let Some((bom, text)) = utf8(&before) else {
        return Err(format!(
            "{} is not UTF-8 text, so it can't be edited here.",
            place.abs.display()
        ));
    };
    let crlf = text.contains("\r\n");
    let (old_f, new_f) = (with_line_ends(old, crlf), with_line_ends(new, crlf));
    let shown = place.abs.display().to_string();
    // Keep exact matches in files with mixed line endings before trying the dominant style.
    let old_match = if text.contains(old) { old } else { &old_f };
    let limit = CHANGE_MAX_BYTES as usize - if bom { 3 } else { 0 };
    let edited = find_edit(text, old_match, &new_f, all, &shown, limit)?;
    if edited.text == text {
        return Err("That edit would not change the file.".to_owned());
    }
    let d = diff::diff(text, &edited.text);
    let where_ = d.first_line.unwrap_or(edited.first_line);
    let mut done = if edited.count > 1 {
        format!("Edited {shown}: replaced {} places.", edited.count)
    } else {
        let lines = |n: usize| {
            if n == 1 {
                "1 line".to_owned()
            } else {
                format!("{n} lines")
            }
        };
        format!(
            "Edited {shown} at line {where_}: {} removed, {} added.",
            lines(d.removed),
            lines(d.added)
        )
    };
    let note = edited
        .fuzzy
        .then(|| "Matched ignoring spaces at the start and end of lines.".to_owned());
    if let Some(n) = &note {
        done.push(' ');
        done.push_str(n);
    }
    Ok(Plan {
        tool: "edit_file".into(),
        kind: "modify",
        path: shown,
        to: None,
        overwrite: false,
        whole_file: is_whole_file(line_count(old_match), line_count(text)),
        diff: d,
        new_folders: Vec::new(),
        note,
        done_text: done,
        action: Action::Modify {
            before_hash: hash(&before),
            new: with_bom(bom, &edited.text),
            place,
        },
    })
}

fn plan_mkdir(folders: &[String], args: &Map<String, Value>) -> Result<Plan, String> {
    let requested = text_arg(args, "path")?;
    match resolve_place(folders, requested).map_err(refusal)? {
        Place::Existing(p) => Err(format!("{} already exists.", p.abs.display())),
        Place::New(place) => {
            let made = new_folders(&place, true)?;
            let path = place.abs.display().to_string();
            Ok(Plan {
                tool: "create_folder".into(),
                kind: "mkdir",
                done_text: format!("Created the folder {path}."),
                path,
                to: None,
                overwrite: false,
                whole_file: false,
                diff: Diff::default(),
                new_folders: made,
                note: None,
                action: Action::Mkdir { place },
            })
        }
    }
}

/// A file's hash through a checked handle (files up to `limit`).
fn hash_of(place: &Allowed, limit: u64) -> Result<String, String> {
    let mut opened = open_allowed(place).map_err(open_fail)?;
    read_change_handle(&mut opened, &place.abs, limit).map(|bytes| hash(&bytes))
}

fn plan_delete(folders: &[String], args: &Map<String, Value>) -> Result<Plan, String> {
    let requested = text_arg(args, "path")?;
    let place = match resolve_place(folders, requested).map_err(refusal)? {
        Place::Existing(p) => p,
        Place::New(p) => return Err(format!("Not found: {}", p.abs.display())),
    };
    let opened = open_allowed(&place).map_err(open_fail)?;
    let path = place.abs.display().to_string();
    if opened.dir {
        let entries =
            win_fs::list_dir(&opened).map_err(|e| format!("Could not look inside {path}: {e}"))?;
        if !entries.is_empty() {
            return Err(format!(
                "{path} is not empty ({} items). Only files and empty folders are deleted.",
                entries.len()
            ));
        }
        drop(opened);
        return Ok(Plan {
            tool: "delete".into(),
            kind: "delete",
            done_text: format!("Deleted the empty folder {path}."),
            path,
            to: None,
            overwrite: false,
            whole_file: false,
            diff: Diff::default(),
            new_folders: Vec::new(),
            note: None,
            action: Action::Delete {
                place,
                dir: true,
                before_hash: None,
            },
        });
    }
    drop(opened);
    let before = read_for_change(&place)?;
    let d = match utf8(&before) {
        Some((_, text)) => diff::diff(text, ""),
        None => Diff {
            text: format!("(binary file, {})", fmt_size(before.len() as u64)),
            ..Diff::default()
        },
    };
    Ok(Plan {
        tool: "delete".into(),
        kind: "delete",
        done_text: format!("Deleted {path}."),
        path,
        to: None,
        overwrite: false,
        whole_file: false,
        diff: d,
        new_folders: Vec::new(),
        note: None,
        action: Action::Delete {
            place,
            dir: false,
            before_hash: Some(hash(&before)),
        },
    })
}

// A bounded walk of the actual subtree, including hidden names. Never move a
// subtree whose descendants cannot all be checked against the hard floor.
fn move_file_count(place: &Allowed) -> Result<Option<usize>, String> {
    const MAX_ENTRIES: usize = 12_000;
    const MAX_DEPTH: usize = 64;
    fn walk(
        place: &Allowed,
        depth: usize,
        entries: &mut usize,
        files: &mut Option<usize>,
    ) -> Result<(), String> {
        let read_error = |e: std::io::Error| {
            format!("Could not check {} before moving: {e}", place.abs.display())
        };
        for entry in std::fs::read_dir(&place.abs).map_err(read_error)? {
            *entries += 1;
            if *entries > MAX_ENTRIES || depth >= MAX_DEPTH {
                return Err("The folder is too large to check safely before moving. Move smaller groups of files.".into());
            }
            // The safety walk continues even when the approval count reaches its bound.
            if *entries > MOVE_COUNT_ENTRIES {
                *files = None;
            }
            let child = Allowed {
                abs: entry.map_err(read_error)?.path(),
                root: place.root.clone(),
            };
            let opened = open_allowed(&child).map_err(open_fail)?;
            if opened.dir {
                walk(&child, depth + 1, entries, files)?;
            } else if opened.links != 1 {
                return Err(format!(
                    "Refused: {} is a hard link, so it cannot be moved.",
                    child.abs.display()
                ));
            } else if let Some(files) = files {
                *files += 1;
            }
        }
        Ok(())
    }
    let mut files = Some(0);
    walk(place, 0, &mut 0, &mut files)?;
    Ok(files)
}

fn move_needs_broad_approval(files: Option<usize>) -> bool {
    files.is_none_or(|count| count > AUTO_MOVE_FILE_LIMIT)
}

fn plan_move(folders: &[String], args: &Map<String, Value>) -> Result<Plan, String> {
    let from_text = text_arg(args, "from")?;
    let to_text = text_arg(args, "to")?;
    let from = match resolve_place(folders, from_text).map_err(refusal)? {
        Place::Existing(p) => p,
        Place::New(p) => return Err(format!("Not found: {}", p.abs.display())),
    };
    let to = match resolve_place(folders, to_text).map_err(refusal)? {
        Place::Existing(p) => {
            return Err(format!(
                "{} already exists; moving never replaces anything. Choose another name, or \
                 delete it first.",
                p.abs.display()
            ));
        }
        Place::New(p) => p,
    };
    if to.missing.len() > 1 {
        return Err(format!(
            "The folder {} doesn't exist. Create it first with create_folder.",
            to.base.join(&to.missing[0]).display()
        ));
    }
    let dir = open_allowed(&from).map_err(open_fail)?.dir;
    if dir && is_within(&to.abs, &from.abs) {
        return Err("A folder can't be moved into itself.".to_owned());
    }
    let file_hash = if dir {
        None
    } else {
        Some(hash_of(&from, MOVE_MAX_BYTES)?)
    };
    let files = if dir {
        move_file_count(&from)?
    } else {
        Some(1)
    };
    let (path, dest) = (from.abs.display().to_string(), to.abs.display().to_string());
    Ok(Plan {
        tool: "move".into(),
        kind: "move",
        done_text: format!("Moved {path} to {dest}."),
        path,
        to: Some(dest),
        overwrite: false,
        whole_file: false,
        diff: Diff::default(),
        new_folders: Vec::new(),
        note: None,
        action: Action::Move {
            from,
            to,
            dir,
            file_hash,
            files,
        },
    })
}

// ---- applying -----------------------------------------------------------------------------------

/// The task the change belongs to: the reply, in its chat, and the store its checkpoints go to.
pub struct TaskCtx<'a> {
    pub store: &'a CheckpointStore,
    pub chat: &'a str,
    pub task: &'a str,
    pub cancel: Option<&'a observatory_ollama::CancelToken>,
}

impl TaskCtx<'_> {
    fn check_stop(&self) -> Result<(), String> {
        if self
            .cancel
            .is_some_and(observatory_ollama::CancelToken::is_cancelled)
        {
            Err("The reply stopped before applying the change.".into())
        } else {
            Ok(())
        }
    }

    fn check_checkpointed_stop(&self, step: u32) -> Result<(), String> {
        self.check_stop()
            .inspect_err(|_| self.store.cancel_step(self.task, step))
    }
}

/// What [`apply`] did: the checkpoint steps recorded (made), and the error if it stopped early
/// (steps made before the error stay recorded, so they can be undone).
#[derive(Debug, Default)]
pub struct Applied {
    pub steps: Vec<u32>,
    pub error: Option<String>,
}

fn new_step(tool: &str, kind: StepKind, path: &Path, root: &Path) -> Step {
    Step {
        step: 0,
        tool: tool.to_owned(),
        kind,
        path: path.display().to_string(),
        to: None,
        root: root.display().to_string(),
        dir: false,
        before_hash: None,
        after_hash: None,
        before: None,
        writing: false,
        at: String::new(),
        undone: false,
    }
}

/// Makes a planned change, checking everything again first. `folders` are the workspace
/// folders the permission engine just allowed the call in.
pub fn apply(plan: &Plan, folders: &[String], ctx: &TaskCtx) -> Applied {
    let mut done = Applied::default();
    if let Err(error) = ctx.check_stop() {
        done.error = Some(error);
        return done;
    }
    let result = match &plan.action {
        Action::Modify {
            place,
            before_hash,
            new,
        } => apply_modify(plan, folders, place, before_hash, new, ctx, &mut done),
        Action::Create { place, new } => apply_new(plan, folders, place, Some(new), ctx, &mut done),
        Action::Mkdir { place } => apply_new(plan, folders, place, None, ctx, &mut done),
        Action::Delete {
            place,
            dir,
            before_hash,
        } => apply_delete(
            plan,
            folders,
            place,
            *dir,
            before_hash.as_ref(),
            ctx,
            &mut done,
        ),
        Action::Move {
            from,
            to,
            dir,
            file_hash,
            ..
        } => apply_move(
            plan,
            folders,
            from,
            to,
            *dir,
            file_hash.as_ref(),
            ctx,
            &mut done,
        ),
    };
    if let Err(e) = result {
        done.error = Some(e);
    }
    done
}

fn changed_meanwhile(path: &Path) -> String {
    format!(
        "{} changed after the change was worked out (perhaps while waiting for the user), so \
         nothing was changed. Read it again and redo the change.",
        path.display()
    )
}

/// The path as planned must still resolve to the same kind of place.
fn existing_again(folders: &[String], place: &Allowed) -> Result<Allowed, String> {
    match resolve_place(folders, &place.abs.display().to_string()).map_err(refusal)? {
        Place::Existing(now) if now == *place => Ok(now),
        _ => Err(changed_meanwhile(&place.abs)),
    }
}

fn new_again(folders: &[String], place: &NewPlace) -> Result<NewPlace, String> {
    match resolve_place(folders, &place.abs.display().to_string()).map_err(refusal)? {
        Place::New(now) if now == *place => Ok(now),
        _ => Err(changed_meanwhile(&place.abs)),
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_modify(
    plan: &Plan,
    folders: &[String],
    place: &Allowed,
    before_hash: &str,
    new: &[u8],
    ctx: &TaskCtx,
    done: &mut Applied,
) -> Result<(), String> {
    let place = existing_again(folders, place)?;
    let mut opened = fsops::open_for_write(&place.abs)
        .map_err(|e| format!("Could not open {}: {e}", place.abs.display()))?;
    check_handle(&opened, &place.abs, &place.root).map_err(refusal)?;
    if opened.dir {
        return Err(changed_meanwhile(&place.abs));
    }
    check_one_name(&opened, &place.abs)?;
    let current = read_capped(&mut opened, CHANGE_MAX_BYTES)
        .map_err(|e| format!("Could not read {}: {e}", place.abs.display()))?
        .ok_or_else(|| changed_meanwhile(&place.abs))?;
    if hash(&current) != before_hash {
        return Err(changed_meanwhile(&place.abs));
    }
    let mut step = new_step(&plan.tool, StepKind::Modify, &place.abs, &place.root);
    step.before_hash = Some(before_hash.to_owned());
    step.after_hash = Some(hash(new));
    let n = ctx
        .store
        .begin_write(ctx.chat, ctx.task, step, Some(&current), new)?;
    ctx.check_checkpointed_stop(n)?;
    if let Err(e) = fsops::rewrite(&mut opened, new) {
        done.steps.push(n);
        return Err(format!(
            "Could not finish writing {}: {e}. Use Undo to put the old content back.",
            place.abs.display()
        ));
    }
    done.steps.push(n);
    ctx.store.finish_write(ctx.task, n)?;
    Ok(())
}

/// Opens a folder that exists, through the folder rules, and checks it is a folder.
fn open_folder(path: &Path, root: &Path) -> Result<Opened, String> {
    let opened = open_allowed(&Allowed {
        abs: path.to_path_buf(),
        root: root.to_path_buf(),
    })
    .map_err(open_fail)?;
    if !opened.dir {
        return Err(format!("{} is a file, not a folder.", path.display()));
    }
    Ok(opened)
}

fn apply_new(
    plan: &Plan,
    folders: &[String],
    place: &NewPlace,
    file: Option<&Vec<u8>>,
    ctx: &TaskCtx,
    done: &mut Applied,
) -> Result<(), String> {
    let place = new_again(folders, place)?;
    // Every folder on the way stays open until the end, so none can be swapped meanwhile.
    let mut held: Vec<Opened> = vec![open_folder(&place.base, &place.root)?];
    let mut cur_path = place.base.clone();
    let folder_names = if file.is_some() {
        &place.missing[..place.missing.len() - 1]
    } else {
        &place.missing[..]
    };
    for name in folder_names {
        let path = cur_path.join(name);
        let step = new_step(&plan.tool, StepKind::Mkdir, &path, &place.root);
        let n = ctx.store.begin_step(ctx.chat, ctx.task, step, None)?;
        let parent = held.last().expect("the base folder is held");
        ctx.check_checkpointed_stop(n)?;
        if let Err(e) = fsops::create_dir_at(parent, &cur_path, name) {
            ctx.store.cancel_step(ctx.task, n);
            return Err(format!("Could not create {}: {e}", path.display()));
        }
        done.steps.push(n);
        let opened = open_exact(&path).map_err(open_fail)?;
        check_handle(&opened, &path, &place.root).map_err(refusal)?;
        held.push(opened);
        cur_path = path;
    }
    let Some(bytes) = file else {
        return Ok(());
    };
    let name = place.missing.last().expect("a new place has a name");
    let path = cur_path.join(name);
    let mut step = new_step(&plan.tool, StepKind::Create, &path, &place.root);
    step.after_hash = Some(hash(bytes));
    let n = ctx
        .store
        .begin_write(ctx.chat, ctx.task, step, None, bytes)?;
    let parent = held.last().expect("the base folder is held");
    ctx.check_checkpointed_stop(n)?;
    let mut opened = match fsops::create_file_at(parent, &cur_path, name) {
        Ok(o) => o,
        Err(e) => {
            ctx.store.cancel_step(ctx.task, n);
            return Err(format!("Could not create {}: {e}", path.display()));
        }
    };
    if let Err(r) = check_handle(&opened, &path, &place.root) {
        drop(opened);
        let _ = fsops::remove_at(parent, &cur_path, name, false);
        ctx.store.cancel_step(ctx.task, n);
        return Err(refusal(r));
    }
    if let Err(e) = fsops::rewrite(&mut opened, bytes) {
        done.steps.push(n);
        return Err(format!(
            "Could not finish writing {}: {e}. Use Undo to remove the incomplete file.",
            path.display()
        ));
    }
    done.steps.push(n);
    ctx.store.finish_write(ctx.task, n)?;
    Ok(())
}

/// The folder holding `place` (inside its allowed folder), opened through the folder rules.
fn parent_of(abs: &Path, root: &Path) -> Result<(Opened, String), String> {
    let parent = abs
        .parent()
        .ok_or_else(|| format!("{} has no folder above it.", abs.display()))?;
    let name = abs
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| format!("{} has no name.", abs.display()))?;
    let opened = open_folder(parent, root)?;
    Ok((opened, name))
}

fn checked_remove_source(place: &Allowed) -> Result<Opened, String> {
    let source = fsops::open_for_remove(&place.abs)
        .map_err(|e| format!("Could not open {}: {e}", place.abs.display()))?;
    check_handle(&source, &place.abs, &place.root).map_err(refusal)?;
    Ok(source)
}

#[allow(clippy::too_many_arguments)]
fn apply_delete(
    plan: &Plan,
    folders: &[String],
    place: &Allowed,
    dir: bool,
    before_hash: Option<&String>,
    ctx: &TaskCtx,
    done: &mut Applied,
) -> Result<(), String> {
    let place = existing_again(folders, place)?;
    let (parent, name) = parent_of(&place.abs, &place.root)?;
    let mut source = checked_remove_source(&place)?;
    if source.dir != dir {
        return Err(changed_meanwhile(&place.abs));
    }
    let before = if dir {
        if !win_fs::list_dir(&source)
            .map_err(|e| e.to_string())?
            .is_empty()
        {
            return Err(changed_meanwhile(&place.abs));
        }
        None
    } else {
        let bytes = read_change_handle(&mut source, &place.abs, CHANGE_MAX_BYTES)?;
        if Some(&hash(&bytes)) != before_hash {
            return Err(changed_meanwhile(&place.abs));
        }
        Some(bytes)
    };
    let mut step = new_step(
        &plan.tool,
        if dir {
            StepKind::Rmdir
        } else {
            StepKind::Delete
        },
        &place.abs,
        &place.root,
    );
    step.dir = dir;
    step.before_hash = before_hash.cloned();
    let n = ctx
        .store
        .begin_step(ctx.chat, ctx.task, step, before.as_deref())?;
    let remove = (|| {
        // Linux does not deny concurrent writers while this handle is open.
        if cfg!(target_os = "linux") && !dir {
            let bytes = read_change_handle(&mut source, &place.abs, CHANGE_MAX_BYTES)?;
            if Some(&hash(&bytes)) != before_hash {
                return Err(changed_meanwhile(&place.abs));
            }
        }
        ctx.check_stop()?;
        fsops::remove_checked(&parent, &name, source)
            .map_err(|e| format!("Could not delete {}: {e}", place.abs.display()))
    })();
    if let Err(e) = remove {
        ctx.store.cancel_step(ctx.task, n);
        return Err(e);
    }
    done.steps.push(n);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn apply_move(
    plan: &Plan,
    folders: &[String],
    from: &Allowed,
    to: &NewPlace,
    dir: bool,
    file_hash: Option<&String>,
    ctx: &TaskCtx,
    done: &mut Applied,
) -> Result<(), String> {
    let from = existing_again(folders, from)?;
    let to = new_again(folders, to)?;
    let (from_parent, name) = parent_of(&from.abs, &from.root)?;
    let to_parent = open_folder(&to.base, &to.root)?;
    let to_name = to.missing.last().expect("a new place has a name");
    let mut step = new_step(&plan.tool, StepKind::Move, &from.abs, &from.root);
    step.to = Some(to.abs.display().to_string());
    step.dir = dir;
    step.before_hash = file_hash.cloned();
    step.after_hash = file_hash.cloned();
    let n = ctx.store.begin_step(ctx.chat, ctx.task, step, None)?;
    let rename = (|| {
        let mut source = checked_remove_source(&from)?;
        if source.dir != dir {
            return Err(changed_meanwhile(&from.abs));
        }
        if dir {
            let files = move_file_count(&from)?;
            if move_needs_broad_approval(files) && !plan.broad_move() {
                return Err(changed_meanwhile(&from.abs));
            }
        } else {
            let bytes = read_change_handle(&mut source, &from.abs, MOVE_MAX_BYTES)?;
            if Some(&hash(&bytes)) != file_hash {
                return Err(changed_meanwhile(&from.abs));
            }
        }
        ctx.check_stop()?;
        fsops::rename_at(&from_parent, &name, &source, &to_parent, &to.base, to_name).map_err(|e| {
            format!(
                "Could not move {} to {}: {e}",
                from.abs.display(),
                to.abs.display()
            )
        })
    })();
    if let Err(e) = rename {
        ctx.store.cancel_step(ctx.task, n);
        return Err(e);
    }
    done.steps.push(n);
    Ok(())
}

// ---- undo ---------------------------------------------------------------------------------------

/// What one path holds now, as undo sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Seen {
    Missing,
    File(String),
    Dir,
}

/// What [`undo`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct UndoReport {
    pub undone: Vec<u32>,
    /// Steps that were not undone, with the reason (nothing of the whole task is undone when a
    /// check fails before any change).
    pub refused: Vec<(u32, String)>,
}

fn seen_now(folders: &[String], path: &str) -> Result<Seen, String> {
    match resolve_place(folders, path).map_err(refusal)? {
        Place::New(_) => Ok(Seen::Missing),
        Place::Existing(place) => {
            let opened = open_allowed(&place).map_err(open_fail)?;
            if opened.dir {
                return Ok(Seen::Dir);
            }
            drop(opened);
            Ok(Seen::File(hash_of(&place, MOVE_MAX_BYTES)?))
        }
    }
}

fn changed_since(path: &str) -> String {
    format!(
        "{path} was changed after this step (by you, another program or a later change in this \
         reply), so undoing it would lose that work."
    )
}

fn matches_write(
    store: &CheckpointStore,
    task: &str,
    step: &Step,
    bytes: &[u8],
    digest: &str,
) -> Result<bool, String> {
    if step.after_hash.as_deref() == Some(digest)
        || (step.writing && step.before_hash.as_deref() == Some(digest))
    {
        return Ok(true);
    }
    store.interrupted_write_matches(task, step, bytes)
}

/// Checks one step can be undone against `state` (what each path holds, as far as undo has
/// got), and updates `state` to after the undo.
fn check_step(
    folders: &[String],
    store: &CheckpointStore,
    task: &str,
    s: &Step,
    state: &mut HashMap<String, Seen>,
) -> Result<(), String> {
    let get = |p: &str, state: &mut HashMap<String, Seen>| -> Result<Seen, String> {
        let k = crate::dev::policy::fold_case(p);
        if let Some(v) = state.get(&k) {
            return Ok(v.clone());
        }
        let v = seen_now(folders, p)?;
        state.insert(k, v.clone());
        Ok(v)
    };
    let set = |p: &str, v: Seen, state: &mut HashMap<String, Seen>| {
        state.insert(crate::dev::policy::fold_case(p), v);
    };
    let after = s.after_hash.clone().unwrap_or_default();
    let before = s.before_hash.clone().unwrap_or_default();
    let matches_current = |digest: &str| -> Result<bool, String> {
        if digest == after {
            return Ok(true);
        }
        if s.writing
            && let Place::Existing(place) = resolve_place(folders, &s.path).map_err(refusal)?
        {
            let bytes = read_for_change(&place)?;
            if hash(&bytes) == digest {
                return matches_write(store, task, s, &bytes, digest);
            }
        }
        Ok(false)
    };
    match s.kind {
        StepKind::Modify => match get(&s.path, state)? {
            Seen::File(h) if matches_current(&h)? => set(&s.path, Seen::File(before), state),
            Seen::Missing => return Err(format!("{} is gone, so it can't be put back.", s.path)),
            _ => return Err(changed_since(&s.path)),
        },
        StepKind::Create => match get(&s.path, state)? {
            Seen::File(h) if matches_current(&h)? => set(&s.path, Seen::Missing, state),
            Seen::Missing => {}
            _ => return Err(changed_since(&s.path)),
        },
        StepKind::Mkdir => match get(&s.path, state)? {
            Seen::Dir => set(&s.path, Seen::Missing, state),
            Seen::Missing => {}
            Seen::File(_) => return Err(changed_since(&s.path)),
        },
        StepKind::Delete | StepKind::Rmdir => match get(&s.path, state)? {
            Seen::Missing => set(
                &s.path,
                if s.kind == StepKind::Rmdir {
                    Seen::Dir
                } else {
                    Seen::File(before)
                },
                state,
            ),
            _ => {
                return Err(format!(
                    "Something new is at {} now, so it is not overwritten.",
                    s.path
                ));
            }
        },
        StepKind::Move => {
            let to = s.to.clone().unwrap_or_default();
            let at_to = get(&to, state)?;
            let fits = match (&at_to, s.dir) {
                (Seen::Dir, true) => true,
                (Seen::File(h), false) => *h == after,
                _ => false,
            };
            if !fits {
                return Err(changed_since(&to));
            }
            if get(&s.path, state)? != Seen::Missing {
                return Err(format!(
                    "Something new is at {} now, so it is not overwritten.",
                    s.path
                ));
            }
            set(&to, Seen::Missing, state);
            set(&s.path, at_to, state);
        }
    }
    Ok(())
}

/// Undoes one step for real (after [`check_step`] passed), checking the disk again.
fn undo_step(
    folders: &[String],
    store: &CheckpointStore,
    task: &str,
    s: &Step,
) -> Result<(), String> {
    let after = s.after_hash.clone().unwrap_or_default();
    let existing = |p: &str| -> Result<Option<Allowed>, String> {
        match resolve_place(folders, p).map_err(refusal)? {
            Place::Existing(a) => Ok(Some(a)),
            Place::New(_) => Ok(None),
        }
    };
    let missing_here = |p: &str| -> Result<NewPlace, String> {
        match resolve_place(folders, p).map_err(refusal)? {
            Place::New(n) if n.missing.len() == 1 => Ok(n),
            Place::New(n) => Err(format!(
                "The folder {} is gone, so {p} can't be put back.",
                n.base.join(&n.missing[0]).display()
            )),
            Place::Existing(_) => Err(format!(
                "Something new is at {p} now, so it is not overwritten."
            )),
        }
    };
    match s.kind {
        StepKind::Modify => {
            let Some(place) = existing(&s.path)? else {
                return Err(format!("{} is gone, so it can't be put back.", s.path));
            };
            let old = store.before_bytes(task, s)?;
            let mut opened = fsops::open_for_write(&place.abs)
                .map_err(|e| format!("Could not open {}: {e}", s.path))?;
            check_handle(&opened, &place.abs, &place.root).map_err(refusal)?;
            check_one_name(&opened, &place.abs)?;
            let now = read_capped(&mut opened, MOVE_MAX_BYTES)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| changed_since(&s.path))?;
            let digest = hash(&now);
            if !matches_write(store, task, s, &now, &digest)? {
                return Err(changed_since(&s.path));
            }
            if s.before_hash.as_deref() == Some(digest.as_str()) {
                return Ok(());
            }
            fsops::rewrite(&mut opened, &old)
                .map_err(|e| format!("Could not write {}: {e}", s.path))
        }
        StepKind::Create | StepKind::Mkdir => {
            let Some(place) = existing(&s.path)? else {
                return Ok(()); // already gone
            };
            let (parent, name) = parent_of(&place.abs, &place.root)?;
            let mut opened = checked_remove_source(&place)?;
            let dir = s.kind == StepKind::Mkdir;
            if opened.dir != dir {
                return Err(changed_since(&s.path));
            }
            if dir {
                let n = win_fs::list_dir(&opened).map_err(|e| e.to_string())?.len();
                if n > 0 {
                    return Err(format!(
                        "The folder {} has {n} item(s) in it now, so it is not removed.",
                        s.path
                    ));
                }
            }
            if !dir {
                let bytes = read_change_handle(&mut opened, &place.abs, MOVE_MAX_BYTES)?;
                if !matches_write(store, task, s, &bytes, &hash(&bytes))? {
                    return Err(changed_since(&s.path));
                }
            }
            fsops::remove_checked(&parent, &name, opened)
                .map_err(|e| format!("Could not remove {}: {e}", s.path))
        }
        StepKind::Delete | StepKind::Rmdir => {
            let place = missing_here(&s.path)?;
            let parent = open_folder(&place.base, &place.root)?;
            let name = &place.missing[0];
            if s.kind == StepKind::Rmdir {
                return fsops::create_dir_at(&parent, &place.base, name)
                    .map_err(|e| format!("Could not create {}: {e}", s.path));
            }
            let old = store.before_bytes(task, s)?;
            let mut opened = fsops::create_file_at(&parent, &place.base, name)
                .map_err(|e| format!("Could not create {}: {e}", s.path))?;
            check_handle(&opened, &place.abs, &place.root).map_err(refusal)?;
            fsops::rewrite(&mut opened, &old)
                .map_err(|e| format!("Could not write {}: {e}", s.path))
        }
        StepKind::Move => {
            let to = s.to.clone().unwrap_or_default();
            let Some(at) = existing(&to)? else {
                return Err(format!("{to} is gone, so it can't be moved back."));
            };
            let back = missing_here(&s.path)?;
            let (from_parent, name) = parent_of(&at.abs, &at.root)?;
            let to_parent = open_folder(&back.base, &back.root)?;
            let mut source = checked_remove_source(&at)?;
            if source.dir != s.dir {
                return Err(changed_since(&to));
            }
            if !s.dir && hash(&read_change_handle(&mut source, &at.abs, MOVE_MAX_BYTES)?) != after {
                return Err(changed_since(&to));
            }
            fsops::rename_at(
                &from_parent,
                &name,
                &source,
                &to_parent,
                &back.base,
                &back.missing[0],
            )
            .map_err(|e| format!("Could not move {to} back: {e}"))
        }
    }
}

/// Undoes step `step` of a task, or (`None`) every step not undone yet, newest first. Every
/// step is checked before anything changes; for the whole task, nothing is undone unless every
/// step can be. `folders` are the workspace folders now: a step outside them is refused.
///
/// `kept_for` (S15) names the reason a step has to stay because another branch of the chat built
/// on it; it is asked before the checks on the disk, which all still apply. With `dry_run`
/// nothing changes and `undone` lists the steps that could be undone.
pub fn undo_beside(
    store: &CheckpointStore,
    folders: &[String],
    chat: &str,
    task: &str,
    step: Option<u32>,
    kept_for: &dyn Fn(&Step) -> Option<String>,
    dry_run: bool,
) -> Result<UndoReport, String> {
    let t = store.task(task)?;
    undo_record(
        store,
        folders,
        chat,
        task,
        t.as_ref(),
        step,
        kept_for,
        dry_run,
    )
}

/// [`undo_beside`] with the reply's record (`t`) already read.
#[allow(clippy::too_many_arguments)]
pub fn undo_record(
    store: &CheckpointStore,
    folders: &[String],
    chat: &str,
    task: &str,
    t: Option<&Task>,
    step: Option<u32>,
    kept_for: &dyn Fn(&Step) -> Option<String>,
    dry_run: bool,
) -> Result<UndoReport, String> {
    let Some(t) = t else {
        return Err(
            "There is nothing to undo for this reply (its checkpoints are gone).".to_owned(),
        );
    };
    if t.chat != chat {
        return Err("That reply belongs to another chat.".to_owned());
    }
    let mut targets: Vec<&Step> =
        match step {
            Some(n) => {
                let s = t
                    .steps
                    .iter()
                    .find(|s| s.step == n)
                    .ok_or_else(|| format!("This reply has no change number {n}."))?;
                if s.undone {
                    return Err("That change was already undone.".to_owned());
                }
                // A later step on the same path must be undone first (else this one would undo
                // over it, or find nothing where it expects its own result).
                let touches = |x: &Step, p: &str| {
                    let k = crate::dev::policy::fold_case(p);
                    crate::dev::policy::fold_case(&x.path) == k
                        || x.to.as_deref().map(crate::dev::policy::fold_case) == Some(k)
                };
                let mine = [Some(s.path.as_str()), s.to.as_deref()];
                if let Some(later) = t.steps.iter().find(|x| {
                    x.step > n && !x.undone && mine.iter().flatten().any(|p| touches(x, p))
                }) {
                    return Ok(UndoReport {
                        undone: Vec::new(),
                        refused: vec![(
                            n,
                            format!(
                                "Change {} of this reply also touched {}; undo that one first.",
                                later.step, s.path
                            ),
                        )],
                    });
                }
                vec![s]
            }
            None => t.steps.iter().filter(|s| !s.undone).collect(),
        };
    targets.sort_by_key(|t| std::cmp::Reverse(t.step));
    if targets.is_empty() {
        return Err("Every change of this reply was already undone.".to_owned());
    }
    let mut report = UndoReport::default();
    let mut state = HashMap::new();
    for s in &targets {
        if let Some(reason) = kept_for(s) {
            report.refused.push((s.step, reason));
        } else if let Err(e) = check_step(folders, store, task, s, &mut state) {
            report.refused.push((s.step, e));
        }
    }
    if !report.refused.is_empty() {
        return Ok(report);
    }
    if dry_run {
        report.undone = targets.iter().map(|s| s.step).collect();
        return Ok(report);
    }
    for s in &targets {
        match undo_step(folders, store, task, s) {
            Ok(()) => report.undone.push(s.step),
            Err(e) => {
                report.refused.push((s.step, e));
                break;
            }
        }
    }
    store.mark_undone(task, &report.undone)?;
    Ok(report)
}

/// [`undo_beside`] with no other branch.
#[cfg(test)]
pub fn undo(
    store: &CheckpointStore,
    folders: &[String],
    chat: &str,
    task: &str,
    step: Option<u32>,
) -> Result<UndoReport, String> {
    undo_beside(store, folders, chat, task, step, &|_| None, false)
}

/// Whether two paths are the same, or one is a folder around the other (S15). Compared as
/// text, the way the permission rules compare paths.
pub fn paths_overlap(a: &str, b: &str) -> bool {
    let parts = |p: &str| -> Vec<String> {
        crate::dev::policy::fold_case(p)
            .split(|c| c == '/' || (cfg!(windows) && c == '\\'))
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let (a, b) = (parts(a), parts(b));
    a.iter().zip(&b).all(|(x, y)| x == y)
}

/// The arguments as kept with the reply: long text (a whole file's content) is cut, since the
/// diff shows the change.
pub fn stored_args(args: &Value) -> Value {
    const KEEP: usize = 2000;
    match args {
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| {
                    let v = match v {
                        Value::String(s) if js_len(s) > KEEP => Value::from(format!(
                            "{}… ({} characters in all)",
                            js_slice(s, KEEP),
                            js_len(s)
                        )),
                        other => other.clone(),
                    };
                    (k.clone(), v)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
#[path = "edits_tests.rs"]
mod tests;
