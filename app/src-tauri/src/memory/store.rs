//! `<data>/memory/`: `about.json` (notes about me) and `project-<24 hex>.json` (one project's).
//!
//! Every write is atomic. A file that can't be read is renamed to `*.damaged-<time>.json` and
//! reported, never written over, and a file from a newer version is left as it is, the way
//! [`crate::knowledge::store`] does both.

use super::text;
use crate::dev::checkpoints::check_store_dir;
use crate::dev::policy;
use crate::knowledge::store::{DAMAGED, Problem, read_json, set_aside};
use observatory_chats::{is_valid_chat_id, new_chat_id, now_iso, write_atomic};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

const FORMAT: &str = "observatory-memory";
pub const VERSION: u64 = 1;
const ABOUT: &str = "about";
const PROJECT: &str = "project-";
/// Notes in one scope.
pub const MAX_NOTES: usize = 200;
/// The biggest file accepted (a full scope is well under 1 MiB).
pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// How many of the replies that used a note are kept.
const USES_KEPT: usize = 20;

pub const GONE: &str = "That memory doesn’t exist any more.";

/// Whose notes: mine, or one project's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    /// `about`, or 24 hex digits made from the project's folder.
    id: String,
    /// The project's folder, as I chose it.
    folder: Option<String>,
}

impl Scope {
    pub fn about() -> Self {
        Self {
            id: ABOUT.to_owned(),
            folder: None,
        }
    }

    /// The project in `folder`, known by the same key as project trust: a folder that was
    /// moved or renamed is another project. `None` when the folder isn't there.
    pub fn project(folder: &str) -> Option<Self> {
        let real = Path::new(folder).canonicalize().ok()?;
        let digest = crate::retrieval::hash(policy::key(&real).as_bytes());
        Some(Self {
            id: digest[..24].to_owned(),
            folder: Some(folder.to_owned()),
        })
    }

    /// A scope by its id alone, for a project whose folder may be gone.
    pub fn from_id(id: &str) -> Result<Self, String> {
        if id == ABOUT || is_valid_chat_id(id) {
            Ok(Self {
                id: id.to_owned(),
                folder: None,
            })
        } else {
            Err("Invalid memory scope".to_owned())
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn folder(&self) -> Option<&str> {
        self.folder.as_deref()
    }

    pub fn is_about(&self) -> bool {
        self.id == ABOUT
    }

    /// What the scope is called: the folder's own name, or "About me".
    pub fn name(&self) -> String {
        name_of(self.is_about(), self.folder())
    }

    fn stem(&self) -> String {
        if self.is_about() {
            ABOUT.to_owned()
        } else {
            format!("{PROJECT}{}", self.id)
        }
    }
}

fn name_of(about: bool, folder: Option<&str>) -> String {
    if about {
        return "About me".to_owned();
    }
    let Some(folder) = folder else {
        return "A project".to_owned();
    };
    folder
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or(folder)
        .to_owned()
}

/// How a note came to be.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    /// Written in the Library.
    #[default]
    You,
    /// "Remember this" on a reply.
    Reply,
    /// The model proposed it and I approved the card.
    Proposal,
    /// Read from an exported file.
    Import,
}

/// Where a note came from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub kind: Origin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// The chat's title then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    /// What had been read before the text was written, in plain words.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    /// The imported file's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// A reply that was sent the note.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Use {
    pub chat_id: String,
    pub message_id: String,
    pub at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    pub id: String,
    pub title: String,
    pub body: String,
    /// When it was pinned; pinned notes are sent in this order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub source: Source,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
    /// The newest replies that used it, newest first.
    #[serde(default)]
    pub used_in: Vec<Use>,
}

/// One scope's file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Book {
    format: String,
    version: u64,
    /// The project's folder, for showing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub updated_at: String,
    #[serde(default)]
    pub memories: Vec<Memory>,
}

impl Book {
    fn new() -> Self {
        Self {
            format: FORMAT.to_owned(),
            version: VERSION,
            folder: None,
            updated_at: now_iso(),
            memories: Vec::new(),
        }
    }

    pub fn find(&mut self, id: &str) -> Result<&mut Memory, String> {
        self.memories
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or_else(|| GONE.to_owned())
    }

    /// Adds a checked note. The same title and text is not kept twice.
    pub fn add(
        &mut self,
        draft: text::Draft,
        pinned: bool,
        source: Source,
    ) -> Result<&Memory, String> {
        self.refuse_double(&draft, None)?;
        if self.memories.len() >= MAX_NOTES {
            return Err(format!(
                "This memory is full: it holds {MAX_NOTES} notes. Delete some you don’t need first."
            ));
        }
        let now = now_iso();
        self.memories.push(Memory {
            id: new_chat_id(),
            title: draft.title,
            body: draft.body,
            pinned_at: pinned.then(|| now.clone()),
            created_at: now.clone(),
            updated_at: now,
            source,
            last_used_at: None,
            used_in: Vec::new(),
        });
        self.memories.last().ok_or_else(|| GONE.to_owned())
    }

    /// Err when another note than `except` already says exactly this.
    pub fn refuse_double(&self, draft: &text::Draft, except: Option<&str>) -> Result<(), String> {
        let same = |m: &&Memory| {
            Some(m.id.as_str()) != except && m.title == draft.title && m.body == draft.body
        };
        match self.memories.iter().find(same) {
            Some(_) => Err("This exact note is already saved here.".to_owned()),
            None => Ok(()),
        }
    }
}

impl Memory {
    pub fn note_use(&mut self, used: Use) {
        self.last_used_at = Some(used.at.clone());
        self.used_in.insert(0, used);
        self.used_in.truncate(USES_KEPT);
    }
}

/// What the page lists for one scope.
#[derive(Debug)]
pub enum Shelf {
    Good(Scope, Book),
    /// Made by a newer version: shown, never changed.
    Newer(Scope),
    /// Its file could not be read just now, or was damaged and moved aside this time.
    Unread(Scope, String),
}

/// Everything in the folder.
#[derive(Debug, Default)]
pub struct Listed {
    pub shelves: Vec<Shelf>,
    /// Files that could not be read and were moved aside, by name.
    pub damaged: Vec<String>,
}

pub struct MemoryStore {
    dir: PathBuf,
    io: Mutex<()>,
}

fn lock(m: &Mutex<()>) -> MutexGuard<'_, ()> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The scope a file name (without `.json`) belongs to.
fn scope_of(stem: &str) -> Option<Scope> {
    let id = if stem == ABOUT {
        stem
    } else {
        stem.strip_prefix(PROJECT)
            .filter(|id| is_valid_chat_id(id))?
    };
    Scope::from_id(id).ok()
}

/// Whether `name` is a file this store writes.
pub fn is_store_file(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".json") else {
        return false;
    };
    scope_of(stem).is_some()
        || stem
            .split_once(DAMAGED)
            .is_some_and(|(of, at)| scope_of(of).is_some() && !at.is_empty())
}

const NEWER: &str = "These notes were saved by a newer version of Observatory. Update the app to use them. They were left as they are.";

impl MemoryStore {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            io: Mutex::default(),
        }
    }

    /// Runs `f` while nothing in the store changes (the backup copies files under it).
    pub fn with_lock<T>(&self, f: impl FnOnce() -> T) -> T {
        let _io = lock(&self.io);
        f()
    }

    fn check_dir(&self) -> Result<bool, String> {
        check_store_dir(&self.dir, "memory")
    }

    fn file(&self, scope: &Scope) -> PathBuf {
        self.dir.join(format!("{}.json", scope.stem()))
    }

    /// The file's book; `None` when there is none yet.
    fn load(&self, scope: &Scope) -> Result<Option<Book>, String> {
        if !self.check_dir()? {
            return Ok(None);
        }
        let path = self.file(scope);
        match read_json::<Book>(&path, FORMAT, VERSION) {
            Ok(book) => Ok(Some(book)),
            Err(Problem::Missing) => Ok(None),
            Err(Problem::Newer(_)) => Err(NEWER.to_owned()),
            Err(Problem::Io(e)) => Err(format!(
                "These notes could not be read just now ({e}). Nothing was changed."
            )),
            Err(Problem::Damaged) => Err(match set_aside(&path) {
                Ok(()) => "The file with these notes was damaged. It was moved aside and kept, and nothing replaced it. A backup may have a good copy.".to_owned(),
                Err(e) => format!("The file with these notes is damaged. {e}"),
            }),
        }
    }

    /// Whether anything is saved for the scope.
    pub fn has(&self, scope: &Scope) -> bool {
        let _io = lock(&self.io);
        self.check_dir().unwrap_or(false) && self.file(scope).is_file()
    }

    /// One scope's notes (none when nothing was saved in it).
    pub fn read(&self, scope: &Scope) -> Result<Vec<Memory>, String> {
        let _io = lock(&self.io);
        Ok(self.load(scope)?.map(|b| b.memories).unwrap_or_default())
    }

    /// Changes one scope's notes and saves them, unless `f` fails.
    pub fn change<T>(
        &self,
        scope: &Scope,
        f: impl FnOnce(&mut Book) -> Result<T, String>,
    ) -> Result<T, String> {
        let _io = lock(&self.io);
        let mut book = self.load(scope)?.unwrap_or_else(Book::new);
        let out = f(&mut book)?;
        if let Some(folder) = scope.folder() {
            book.folder = Some(folder.to_owned());
        }
        book.updated_at = now_iso();
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("The memory folder could not be made ({e})."))?;
        self.check_dir()?;
        let bytes = serde_json::to_vec_pretty(&book).map_err(|e| e.to_string())?;
        write_atomic(&self.file(scope), &bytes)
            .map_err(|e| format!("The note could not be saved. {e}"))?;
        Ok(out)
    }

    /// Every scope with a file, mine first, then projects by name.
    pub fn list(&self) -> Result<Listed, String> {
        let _io = lock(&self.io);
        let mut out = Listed::default();
        if !self.check_dir()? {
            return Ok(out);
        }
        for name in self.names()? {
            let Some(scope) = name.strip_suffix(".json").and_then(scope_of) else {
                continue;
            };
            let path = self.dir.join(&name);
            out.shelves
                .push(match read_json::<Book>(&path, FORMAT, VERSION) {
                    Ok(book) => {
                        let scope = Scope {
                            folder: book.folder.clone(),
                            ..scope
                        };
                        Shelf::Good(scope, book)
                    }
                    Err(Problem::Newer(v)) => Shelf::Newer(Scope {
                        folder: v["folder"].as_str().map(str::to_owned),
                        ..scope
                    }),
                    Err(_) => match self.load(&scope) {
                        Err(why) => Shelf::Unread(scope, why),
                        Ok(_) => continue,
                    },
                });
        }
        out.damaged = self
            .names()?
            .into_iter()
            .filter(|n| n.contains(DAMAGED))
            .collect();
        out.shelves.sort_by_key(|s| {
            let (Shelf::Good(scope, _) | Shelf::Newer(scope) | Shelf::Unread(scope, _)) = s;
            (!scope.is_about(), scope.name().to_lowercase())
        });
        Ok(out)
    }

    /// The names of this store's own plain files.
    fn names(&self) -> Result<Vec<String>, String> {
        let entries = fs::read_dir(&self.dir)
            .map_err(|e| format!("The memory folder could not be listed ({e})."))?;
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|e| {
                fs::symlink_metadata(e.path())
                    .is_ok_and(|m| m.is_file() && !crate::win_fs::is_link(&m))
            })
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| is_store_file(n))
            .collect();
        names.sort();
        Ok(names)
    }

    /// Deletes one scope's file, or every scope's, with the copies that were moved aside.
    /// Returns how many notes there were.
    pub fn forget(&self, scope: Option<&Scope>) -> Result<usize, String> {
        let _io = lock(&self.io);
        if !self.check_dir()? {
            return Ok(0);
        }
        let mut notes = 0;
        for name in self.names()? {
            let stem = name.trim_end_matches(".json");
            let of = scope_of(stem.split_once(DAMAGED).map_or(stem, |(of, _)| of));
            if scope.is_some_and(|s| of.as_ref().is_none_or(|of| of.id != s.id)) {
                continue;
            }
            let path = self.dir.join(&name);
            if let Ok(book) = read_json::<Book>(&path, FORMAT, VERSION) {
                notes += book.memories.len();
            }
            fs::remove_file(&path).map_err(|e| format!("{name} could not be deleted ({e})."))?;
        }
        Ok(notes)
    }

    /// Removes temporary files left by an interrupted save. Returns how many.
    pub fn sweep_temp_files(&self, older_than: std::time::Duration) -> usize {
        if !self.check_dir().unwrap_or(false) {
            return 0;
        }
        let _io = lock(&self.io);
        observatory_chats::sweep_temp_files(&self.dir, older_than).len()
    }
}
