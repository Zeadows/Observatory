//! Skills: short Markdown checklists the model may use, ported from LOCAL's
//! `server/skills/store.js`. Observatory keeps its own copy in `<app data dir>/skills` (filled
//! with LOCAL's starter skills the first time, see [`seed_starters`]); it never reads or writes
//! LOCAL's folder.
//!
//! Layout:  `skills/CORE.md`                    sent with every message (while skills are on)
//!          `skills/<group>/<name>/SKILL.md`    one skill; starts with name/description/group
//!          `skills/README.md`                  for the owner, never read by the app
//!
//! Safety rules (LOCAL's):
//! - Only `.md` files inside the skills folder are ever read or written.
//! - Names and groups: lowercase letters, digits and dashes only. No `..`, no slashes.
//! - Links (symlinks, junctions, hard links) are refused at every level, and every file's real
//!   path must still be inside the real skills folder.
//!
//! A skill is plain text. Nothing here gives the model a tool, a file or a permission.

use crate::chat::service::js_len;
use crate::dev::policy::real_path;
use crate::dev::tools::name_order;
use crate::win_fs;
use observatory_chats::write_atomic;
use sha2::{Digest, Sha256};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const MAX_SKILL_CHARS: usize = 16_000; // about 4,000 tokens; starter skills are far smaller
pub const MAX_CORE_CHARS: usize = 4_000;
pub const MAX_DESCRIPTION_CHARS: usize = 300;
const CORE_FILE: &str = "CORE.md";
const SKILL_FILE: &str = "SKILL.md";

/// A refusal with LOCAL's HTTP status (400 bad input, 404 gone, 409 clash, 500 folder broken).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillError {
    pub message: String,
    pub status: u16,
}

impl SkillError {
    fn new(message: impl Into<String>) -> Self {
        Self::with_status(message, 400)
    }

    fn with_status(message: impl Into<String>, status: u16) -> Self {
        Self {
            message: message.into(),
            status,
        }
    }
}

impl std::fmt::Display for SkillError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

fn io_error(e: &io::Error) -> SkillError {
    SkillError::with_status(e.to_string(), 500)
}

/// JavaScript's `trim()` (Unicode white space and the byte order mark).
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// Cautious token estimate: 3.5 characters per token (LOCAL checked it against real counts:
/// prose is about 3.8, code about 3.4, so this errs on the side of over-counting).
pub const CHARS_PER_TOKEN: f64 = 3.5;

pub fn estimate_tokens(text: &str) -> u64 {
    estimate_tokens_for(js_len(text))
}

/// The estimate for `chars` UTF-16 units of text.
pub fn estimate_tokens_for(chars: usize) -> u64 {
    (chars as f64 / CHARS_PER_TOKEN).ceil() as u64
}

/// True only for a plain name: a-z, 0-9 and dashes, 1 to 40 long, not starting with a dash.
pub fn is_valid_name(value: &str) -> bool {
    let mut bytes = value.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && value.len() <= 40
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !is_device_name(value)
}

/// Windows' reserved device names (`con`, `nul`, `com1`…): a folder or file with one of these
/// names can't be made or opened normally (security review 2026-12-09).
fn is_device_name(value: &str) -> bool {
    matches!(value, "con" | "prn" | "aux" | "nul")
        || (value.len() == 4
            && (value.starts_with("com") || value.starts_with("lpt"))
            && value.as_bytes()[3].is_ascii_digit())
}

pub fn check_name(value: &str, what: &str) -> Result<(), SkillError> {
    if is_valid_name(value) {
        Ok(())
    } else {
        Err(SkillError::new(format!(
            "{what} must be 1 to 40 lowercase letters, numbers or dashes (no dots, slashes or spaces), and not a name Windows reserves (con, nul, com1…)"
        )))
    }
}

/// One skill as read from its `SKILL.md`.
#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub group: String,
    pub body: String,
    /// The body, trimmed: what the model gets.
    pub text: String,
    pub tokens: u64,
    /// `group/name/SKILL.md`, relative to the skills folder.
    pub path: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Core {
    pub text: String,
    pub tokens: u64,
    pub words: usize,
}

/// A file that is not used, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub path: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    pub core: Option<Core>,
    pub skills: Vec<Skill>,
    pub problems: Vec<Problem>,
}

/// The three header lines and the body of a `SKILL.md`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub name: String,
    pub description: String,
    pub group: String,
    pub body: String,
}

/// Splits a `SKILL.md` into its header lines and body (LOCAL's `parseSkillFile`).
pub fn parse_skill_file(text: &str) -> Result<Parsed, SkillError> {
    let normal = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n");
    let malformed = || SkillError::new("The file must start with a header between --- lines");
    let rest = normal.strip_prefix("---\n").ok_or_else(malformed)?;
    let end = rest.find("\n---").ok_or_else(malformed)?;
    let header = &rest[..end];
    let after = &rest[end + 4..];
    let body = after.strip_prefix('\n').unwrap_or(after);
    let (mut name, mut description, mut group) = (None, None, None);
    for line in header.split('\n') {
        if js_trim(line).is_empty() {
            continue;
        }
        let Some(colon) = line.find(':') else {
            let short: String = line.chars().take(60).collect();
            return Err(SkillError::new(format!(
                "Header line without a colon: \"{short}\""
            )));
        };
        let key = js_trim(&line[..colon]).to_lowercase();
        let value = js_trim(&line[colon + 1..]).to_owned();
        match key.as_str() {
            "name" => name = Some(value),
            "description" => description = Some(value),
            "group" => group = Some(value),
            _ => return Err(SkillError::new(format!("Unknown header line: {key}"))),
        }
    }
    let need = |v: Option<String>, key: &str| {
        v.filter(|s| !s.is_empty())
            .ok_or_else(|| SkillError::new(format!("The header needs a {key} line")))
    };
    Ok(Parsed {
        name: need(name, "name")?,
        description: need(description, "description")?,
        group: need(group, "group")?,
        body: body.trim_start_matches('\n').to_owned(),
    })
}

/// LOCAL's `buildSkillFile`: the app writes the header, so it can't be broken.
pub fn build_skill_file(name: &str, description: &str, group: &str, body: &str) -> String {
    let body = body.replace("\r\n", "\n");
    format!(
        "---\nname: {name}\ndescription: {description}\ngroup: {group}\n---\n{}",
        body.trim_start_matches('\n')
    )
}

/// `/^use when\b/i`.
fn starts_with_use_when(d: &str) -> bool {
    let Some(head) = d.get(..8) else { return false };
    if !head.eq_ignore_ascii_case("use when") {
        return false;
    }
    !d[8..]
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// LOCAL's `checkDescription`: one line starting "Use when", at most 300 characters.
pub fn check_description(value: &str) -> Result<String, SkillError> {
    let d = js_trim(value);
    if d.is_empty() {
        return Err(SkillError::new("Description is empty"));
    }
    if d.contains(['\r', '\n']) {
        return Err(SkillError::new("Description must be one line"));
    }
    if js_len(d) > MAX_DESCRIPTION_CHARS {
        return Err(SkillError::new(format!(
            "Description is too long (max {MAX_DESCRIPTION_CHARS} characters)"
        )));
    }
    if !starts_with_use_when(d) {
        return Err(SkillError::new("Description must start with \"Use when\""));
    }
    Ok(d.to_owned())
}

fn check_body(value: &str) -> Result<(), SkillError> {
    if js_trim(value).is_empty() {
        return Err(SkillError::new("Skill text is empty"));
    }
    if js_len(value) > MAX_SKILL_CHARS {
        return Err(SkillError::new(format!(
            "Skill text is too long (max {MAX_SKILL_CHARS} characters)"
        )));
    }
    if value
        .trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .starts_with("---")
    {
        return Err(SkillError::new(
            "Skill text must not start with --- (the app writes the header itself)",
        ));
    }
    Ok(())
}

/// Why a Markdown file could not be read.
enum ReadError {
    Missing,
    Refused(String),
}

/// The comparison key for "inside the skills folder" (Windows compares without case). S9: on
/// Linux the path is kept as it is, because a `\` there is part of a name, not a separator.
fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) {
        s.replace('/', "\\").to_lowercase()
    } else {
        s.into_owned()
    }
}

/// The separator in a [`path_key`].
const KEY_SEP: char = if cfg!(windows) { '\\' } else { '/' };

/// The [`path_key`] prefix every path inside `real_root` starts with.
fn root_prefix(real_root: &Path) -> String {
    format!("{}{KEY_SEP}", path_key(real_root).trim_end_matches(KEY_SEP))
}

/// What a skill needs to be saved (LOCAL's save body).
#[derive(Clone, Debug, Default)]
pub struct SkillInput {
    pub name: String,
    pub group: String,
    pub description: String,
    pub body: String,
    pub original_name: Option<String>,
}

/// `<data>/skills`. Every read is fresh, so edits apply from the next message.
#[derive(Debug)]
pub struct SkillStore {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl SkillStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            lock: Mutex::new(()),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Runs `f` while holding the skills lock, so no skill is saved meanwhile (S3: a backup
    /// copies the files this way).
    pub fn with_lock<T>(&self, f: impl FnOnce() -> T) -> T {
        let _guard = self.locked();
        f()
    }

    fn locked(&self) -> std::sync::MutexGuard<'_, ()> {
        self.lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The real path of the skills folder, or `None` if it doesn't exist. A linked skills
    /// folder is refused.
    fn root(&self) -> Result<Option<PathBuf>, SkillError> {
        let st = match fs::symlink_metadata(&self.dir) {
            Ok(st) => st,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_error(&e)),
        };
        if win_fs::is_link(&st) || !st.is_dir() {
            return Err(SkillError::with_status(
                "The skills folder is a link or not a folder",
                500,
            ));
        }
        real_path(&self.dir).map(Some).map_err(|e| io_error(&e))
    }

    /// Reads one `.md` file inside the skills folder, refusing links, hard links and anything
    /// outside.
    fn read_md(
        &self,
        real_root: &Path,
        file: &Path,
        max_chars: usize,
    ) -> Result<String, ReadError> {
        let refuse = |m: &str| ReadError::Refused(m.to_owned());
        let is_md = file
            .extension()
            .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("md"));
        if !is_md {
            return Err(refuse("Only .md files are read"));
        }
        let st = match fs::symlink_metadata(file) {
            Ok(st) => st,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(ReadError::Missing),
            Err(e) => return Err(ReadError::Refused(e.to_string())),
        };
        if win_fs::is_link(&st) {
            return Err(refuse("is a link (refused)"));
        }
        if !st.is_file() {
            return Err(refuse("is not a file"));
        }
        match win_fs::hard_link_count(file) {
            Ok(1) => {}
            Ok(_) => return Err(refuse("is a hard link (refused)")),
            Err(e) => return Err(ReadError::Refused(e.to_string())),
        }
        if st.len() > (max_chars * 4 + 1024) as u64 {
            return Err(refuse("is too big"));
        }
        let real = real_path(file).map_err(|e| ReadError::Refused(e.to_string()))?;
        let root = root_prefix(real_root);
        if !path_key(&real).starts_with(&root) {
            return Err(refuse("is outside the skills folder (refused)"));
        }
        let bytes = fs::read(&real).map_err(|e| ReadError::Refused(e.to_string()))?;
        let text = String::from_utf8_lossy(&bytes);
        if js_len(text.strip_prefix('\u{feff}').unwrap_or(&text)) > max_chars {
            return Err(ReadError::Refused(format!(
                "is too long (max {max_chars} characters)"
            )));
        }
        Ok(text.into_owned())
    }

    /// `group/name/…` relative to the skills folder, with forward slashes.
    fn rel(&self, p: &Path) -> String {
        p.strip_prefix(&self.dir)
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// Reads everything, fresh each time (LOCAL's `load`).
    pub fn load(&self) -> Result<Loaded, SkillError> {
        let mut out = Loaded::default();
        let Some(real_root) = self.root()? else {
            return Ok(out);
        };

        match self.read_md(&real_root, &self.dir.join(CORE_FILE), MAX_CORE_CHARS) {
            Ok(text) => {
                let text = js_trim(&text).to_owned();
                if !text.is_empty() {
                    out.core = Some(Core {
                        tokens: estimate_tokens(&text),
                        words: text.split_whitespace().count(),
                        text,
                    });
                }
            }
            Err(ReadError::Missing) => {}
            Err(ReadError::Refused(reason)) => out.problems.push(Problem {
                path: CORE_FILE.to_owned(),
                reason,
            }),
        }

        let mut groups = entries(&self.dir).map_err(|e| io_error(&e))?;
        groups.sort_by(|a, b| name_order(&a.0, &b.0));
        for (gname, gmeta) in groups {
            let group_path = self.dir.join(&gname);
            let link = win_fs::is_link(&gmeta);
            if !link && gmeta.is_file() {
                continue; // CORE.md, README.md and anything else at the top are not skills
            }
            if link {
                out.problems.push(Problem {
                    path: self.rel(&group_path),
                    reason: "is a link (refused)".to_owned(),
                });
                continue;
            }
            if !gmeta.is_dir() {
                continue;
            }
            if !is_valid_name(&gname) {
                out.problems.push(Problem {
                    path: self.rel(&group_path),
                    reason: "group folder name must be lowercase letters, numbers or dashes"
                        .to_owned(),
                });
                continue;
            }
            let mut skills = entries(&group_path).unwrap_or_default();
            skills.sort_by(|a, b| name_order(&a.0, &b.0));
            for (sname, smeta) in skills {
                let skill_dir = group_path.join(&sname);
                if win_fs::is_link(&smeta) {
                    out.problems.push(Problem {
                        path: self.rel(&skill_dir),
                        reason: "is a link (refused)".to_owned(),
                    });
                    continue;
                }
                if !smeta.is_dir() {
                    continue;
                }
                if !is_valid_name(&sname) {
                    out.problems.push(Problem {
                        path: self.rel(&skill_dir),
                        reason: "skill folder name must be lowercase letters, numbers or dashes"
                            .to_owned(),
                    });
                    continue;
                }
                let file = skill_dir.join(SKILL_FILE);
                let text = match self.read_md(&real_root, &file, MAX_SKILL_CHARS + 1000) {
                    Ok(text) => text,
                    Err(e) => {
                        out.problems.push(Problem {
                            path: self.rel(&file),
                            reason: match e {
                                ReadError::Missing => "has no SKILL.md".to_owned(),
                                ReadError::Refused(r) => r,
                            },
                        });
                        continue;
                    }
                };
                let parsed = match parse_skill_file(text.strip_prefix('\u{feff}').unwrap_or(&text))
                {
                    Ok(p) => p,
                    Err(e) => {
                        out.problems.push(Problem {
                            path: self.rel(&file),
                            reason: e.message,
                        });
                        continue;
                    }
                };
                if parsed.name != sname || parsed.group != gname {
                    out.problems.push(Problem {
                        path: self.rel(&file),
                        reason: format!(
                            "header says {}/{}, but the folders are {gname}/{sname}",
                            parsed.group, parsed.name
                        ),
                    });
                    continue;
                }
                let text = js_trim(&parsed.body).to_owned();
                out.skills.push(Skill {
                    tokens: estimate_tokens(&text),
                    name: parsed.name,
                    description: parsed.description,
                    group: parsed.group,
                    body: parsed.body,
                    text,
                    path: self.rel(&file),
                });
            }
        }

        // A name must be unique across groups, because /name and load_skill use the name alone.
        let count = |name: &str, list: &[Skill]| list.iter().filter(|s| s.name == name).count();
        let all = std::mem::take(&mut out.skills);
        for s in &all {
            if count(&s.name, &all) == 1 {
                out.skills.push(s.clone());
            } else {
                out.problems.push(Problem {
                    path: s.path.clone(),
                    reason: format!("the name \"{}\" is used by more than one skill", s.name),
                });
            }
        }
        Ok(out)
    }

    /// One skill by name, or `None`. The name is checked before anything touches the disk.
    pub fn get(&self, name: &str) -> Result<Option<Skill>, SkillError> {
        if !is_valid_name(name) {
            return Ok(None);
        }
        Ok(self.load()?.skills.into_iter().find(|s| s.name == name))
    }

    /// Makes sure `skills/<group>/<name>/` exist as real folders (never through a link).
    fn ensure_dir(&self, real_root: &Path, group: &str, name: &str) -> Result<(), SkillError> {
        let root = root_prefix(real_root);
        for p in [self.dir.join(group), self.dir.join(group).join(name)] {
            match fs::symlink_metadata(&p) {
                Ok(st) if win_fs::is_link(&st) => {
                    return Err(SkillError::new(format!(
                        "{} is a link (refused)",
                        self.rel(&p)
                    )));
                }
                Ok(st) if !st.is_dir() => {
                    return Err(SkillError::new(format!(
                        "{} is a file, not a folder",
                        self.rel(&p)
                    )));
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    fs::create_dir(&p).map_err(|e| io_error(&e))?;
                }
                Err(e) => return Err(io_error(&e)),
            }
            let real = real_path(&p).map_err(|e| io_error(&e))?;
            if !path_key(&real).starts_with(&root) {
                return Err(SkillError::new("Refused: outside the skills folder"));
            }
        }
        Ok(())
    }

    fn remove_skill_files(&self, skill: &Skill) -> Result<(), SkillError> {
        let folder = self.dir.join(&skill.group).join(&skill.name);
        fs::remove_file(folder.join(SKILL_FILE)).map_err(|e| io_error(&e))?;
        // Remove the now-empty folders only; anything else left in them stays.
        for p in [folder, self.dir.join(&skill.group)] {
            if fs::remove_dir(&p).is_err() {
                break;
            }
        }
        Ok(())
    }

    /// Adds or replaces a skill (`original_name`: the skill being edited; it may be renamed or
    /// moved to another group). Returns the saved skill.
    pub fn save(&self, input: &SkillInput) -> Result<Skill, SkillError> {
        check_name(&input.name, "Skill name")?;
        check_name(&input.group, "Group name")?;
        let description = check_description(&input.description)?;
        check_body(&input.body)?;
        if let Some(o) = &input.original_name {
            check_name(o, "Original skill name")?;
        }
        let _guard = self.locked();
        let real_root = self
            .root()?
            .ok_or_else(|| SkillError::with_status("The skills folder is missing", 500))?;
        let skills = self.load()?.skills;
        let original = match &input.original_name {
            Some(o) => Some(
                skills
                    .iter()
                    .find(|s| &s.name == o)
                    .cloned()
                    .ok_or_else(|| SkillError::with_status("That skill no longer exists", 404))?,
            ),
            None => None,
        };
        if let Some(clash) = skills
            .iter()
            .find(|s| s.name == input.name && Some(*s) != original.as_ref())
        {
            return Err(SkillError::with_status(
                format!(
                    "A skill called \"{}\" already exists (in {})",
                    input.name, clash.group
                ),
                409,
            ));
        }
        self.ensure_dir(&real_root, &input.group, &input.name)?;
        let file = self
            .dir
            .join(&input.group)
            .join(&input.name)
            .join(SKILL_FILE);
        let text = build_skill_file(&input.name, &description, &input.group, &input.body);
        write_atomic(&file, text.as_bytes())
            .map_err(|e| SkillError::with_status(e.to_string(), 500))?;
        if let Some(o) = &original
            && (o.name != input.name || o.group != input.group)
        {
            self.remove_skill_files(o)?;
        }
        self.load()?
            .skills
            .into_iter()
            .find(|s| s.name == input.name)
            .ok_or_else(|| {
                SkillError::with_status("The skill was saved but can't be read back", 500)
            })
    }

    /// Deletes one skill's `SKILL.md` (and its folder, if that leaves it empty).
    pub fn remove(&self, name: &str) -> Result<Skill, SkillError> {
        check_name(name, "Skill name")?;
        let _guard = self.locked();
        let skill = self
            .get(name)?
            .ok_or_else(|| SkillError::with_status("That skill no longer exists", 404))?;
        self.remove_skill_files(&skill)?;
        Ok(skill)
    }

    /// Replaces `CORE.md`.
    pub fn save_core(&self, text: &str) -> Result<Option<Core>, SkillError> {
        if js_trim(text).is_empty() {
            return Err(SkillError::new("CORE.md text is empty"));
        }
        if js_len(text) > MAX_CORE_CHARS {
            return Err(SkillError::new(format!(
                "CORE.md is too long (max {MAX_CORE_CHARS} characters)"
            )));
        }
        let _guard = self.locked();
        self.root()?
            .ok_or_else(|| SkillError::with_status("The skills folder is missing", 500))?;
        let file = self.dir.join(CORE_FILE);
        match fs::symlink_metadata(&file) {
            Ok(st) => {
                let linked = win_fs::is_link(&st)
                    || !st.is_file()
                    || win_fs::hard_link_count(&file).map_or(true, |n| n > 1);
                if linked {
                    return Err(SkillError::new("CORE.md is a link (refused)"));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_error(&e)),
        }
        write_atomic(&file, text.replace("\r\n", "\n").as_bytes())
            .map_err(|e| SkillError::with_status(e.to_string(), 500))?;
        Ok(self.load()?.core)
    }
}

/// `(name, metadata without following links)` for each entry of a folder.
fn entries(dir: &Path) -> io::Result<Vec<(String, fs::Metadata)>> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        if let Ok(meta) = fs::symlink_metadata(e.path()) {
            out.push((e.file_name().to_string_lossy().into_owned(), meta));
        }
    }
    Ok(out)
}

// ---- LOCAL's starter skills ---------------------------------------------------------------

/// Observatory's starter `CORE.md` (also what "Restore the original" writes back).
pub const STARTER_CORE: &str = include_str!("../../starter-skills/CORE.md");

// The original seeded file and the text written by "Restore the original".
const SHIPPED_CORE_HASHES: &[&str] = &[
    "f8f31e9bda0cd15a17b432f3c534ef3122aea24fd9a35f52b5c25ac52684a01a",
    "0318c103178751b4ad2e5657222066ec03adead9cf98eb3d51027b2956bfe03b",
];

/// The starter skills, originally copied from LOCAL's `app/skills`.
pub const STARTERS: &[(&str, &str)] = &[
    ("CORE.md", STARTER_CORE),
    ("README.md", include_str!("../../starter-skills/README.md")),
    (
        "coding/code-review/SKILL.md",
        include_str!("../../starter-skills/coding/code-review/SKILL.md"),
    ),
    (
        "coding/debugging/SKILL.md",
        include_str!("../../starter-skills/coding/debugging/SKILL.md"),
    ),
    (
        "coding/frontend-ui/SKILL.md",
        include_str!("../../starter-skills/coding/frontend-ui/SKILL.md"),
    ),
    (
        "coding/javascript-typescript/SKILL.md",
        include_str!("../../starter-skills/coding/javascript-typescript/SKILL.md"),
    ),
    (
        "coding/python/SKILL.md",
        include_str!("../../starter-skills/coding/python/SKILL.md"),
    ),
    (
        "coding/writing-tests/SKILL.md",
        include_str!("../../starter-skills/coding/writing-tests/SKILL.md"),
    ),
    (
        "design/ui-ux-design/SKILL.md",
        include_str!("../../starter-skills/design/ui-ux-design/SKILL.md"),
    ),
];

/// Seeds a new skills folder or updates an unchanged copy of a shipped CORE.md.
/// Returns whether a new folder was seeded.
pub fn seed_starters(dir: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(dir) {
        Ok(_) => {
            let store = SkillStore::new(dir);
            let file = dir.join(CORE_FILE);
            if let Ok(Some(root)) = store.root()
                && let Ok(text) = store.read_md(&root, &file, MAX_CORE_CHARS)
            {
                let hash: String = Sha256::digest(text.as_bytes())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                if SHIPPED_CORE_HASHES.contains(&hash.as_str()) {
                    write_atomic(&file, STARTER_CORE.as_bytes()).map_err(io::Error::other)?;
                }
            }
            return Ok(false);
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    // Written into a temporary folder first, so a half-written set is never taken as the
    // owner's own folder on the next start.
    let tmp = dir.with_file_name(format!(
        "{}.seeding",
        dir.file_name()
            .map_or_else(Default::default, |n| n.to_string_lossy())
    ));
    let _ = fs::remove_dir_all(&tmp);
    for (rel, text) in STARTERS {
        let path = tmp.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, text)?;
    }
    fs::rename(&tmp, dir)?;
    Ok(true)
}
