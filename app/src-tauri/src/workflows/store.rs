//! `<data>/workflows/`: a folder for each workflow (`workflow.json`, and `run-<id>.json` for its
//! last runs) and `picks.json`, the files and folders I chose for boxes.
//!
//! Every write is atomic. A file that can't be read is renamed to `*.damaged-<time>.json`,
//! reported, and never written over. A file from a newer version is left as it is.
//!
//! `<data>/workflow-reviews.json` holds what I agreed a workflow may do. It is about this PC and
//! is not in backups or exports. On another PC, or once this file is gone, every workflow asks
//! again; a restore on the same PC leaves the file, and with it my answers, as they are.

use super::model::{MAX_BYTES, Refusal, Workflow, check_name};
use crate::dev::checkpoints::check_store_dir;
use observatory_chats::{is_valid_chat_id, new_chat_id, now_iso, write_atomic};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

pub const WORKFLOW_FILE: &str = "workflow.json";
pub const PICKS_FILE: &str = "picks.json";
const RUN: &str = "run-";
const DAMAGED: &str = ".damaged-";
const DELETING: &str = "deleting-";
const RUN_FORMAT: &str = "observatory-workflow-run";
const PICKS_FORMAT: &str = "observatory-workflow-picks";
const REVIEWS_FORMAT: &str = "observatory-workflow-reviews";
pub const VERSION: u64 = 1;
/// Runs kept for each workflow, and the most they may take together.
pub const MAX_RUNS: usize = 20;
const MAX_RUN_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_FILE: u64 = 64 * 1024 * 1024;
/// The biggest record of one run. A backup refuses a file over [`MAX_FILE`], so a record is
/// shortened long before that.
const MAX_RECORD: usize = 32 * 1024 * 1024;
pub const MAX_WORKFLOWS: usize = 500;

pub const GONE: &str = "That workflow doesn’t exist any more.";

/// What was chosen in the system dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PickKind {
    File,
    Folder,
    Save,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pick {
    pub kind: PickKind,
    pub path: String,
    pub added_at: String,
}

/// What I agreed to for one workflow: the keys of its abilities (see `review.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    /// It came from a file, so it asks before its first run whatever it does.
    #[serde(default)]
    pub imported: bool,
    #[serde(default)]
    pub agreed: Option<BTreeSet<String>>,
}

#[derive(Debug)]
pub enum Entry {
    Good(Box<Workflow>),
    Newer { id: String, name: String },
    Damaged { id: String, reason: String },
}

pub struct WorkflowStore {
    dir: PathBuf,
    reviews: PathBuf,
    io: Mutex<()>,
}

enum Problem {
    Missing,
    Io(io::Error),
    Newer,
    Damaged,
}

fn read_bytes(path: &Path, max: u64) -> Result<Vec<u8>, Problem> {
    let meta = fs::symlink_metadata(path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            Problem::Missing
        } else {
            Problem::Io(e)
        }
    })?;
    if !meta.is_file() || crate::win_fs::is_link(&meta) || meta.len() > max {
        return Err(Problem::Io(io::Error::other("it is not a plain file")));
    }
    fs::read(path).map_err(Problem::Io)
}

/// A small file of ours with a `format`, a `version` and one map.
fn read_ours(path: &Path, format: &str) -> Result<Value, Problem> {
    let bytes = read_bytes(path, MAX_FILE)?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| Problem::Damaged)?;
    if value["format"] != format {
        return Err(Problem::Damaged);
    }
    match value["version"].as_u64() {
        Some(v) if v > VERSION => Err(Problem::Newer),
        Some(_) => Ok(value),
        None => Err(Problem::Damaged),
    }
}

/// Renames a file that can't be read, keeping its bytes.
fn set_aside(path: &Path) -> Result<(), String> {
    let stem = path
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let at = now_iso().replace([':', '.'], "-");
    let free = (0..100)
        .map(|n| {
            let more = if n == 0 {
                String::new()
            } else {
                format!("-{n}")
            };
            path.with_file_name(format!("{stem}{DAMAGED}{at}{more}.json"))
        })
        .find(|to| !to.exists());
    match free {
        Some(to) => fs::rename(path, to).map_err(|e| e.to_string()),
        None => Err("no free name".to_owned()),
    }
    .map_err(|e| format!("It could not be moved aside ({e}), so it was left as it is."))
}

fn run_id(name: &str) -> Option<&str> {
    let id = name.strip_prefix(RUN)?.strip_suffix(".json")?;
    is_valid_chat_id(id).then_some(id)
}

/// Whether `name` is a file this store writes in a workflow's folder.
pub fn is_store_file(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".json") else {
        return false;
    };
    let ours = |stem: &str| stem == "workflow" || run_id(&format!("{stem}.json")).is_some();
    ours(stem)
        || stem
            .split_once(DAMAGED)
            .is_some_and(|(of, at)| ours(of) && !at.is_empty())
}

/// Whether `name` is a file this store writes beside the workflows' folders.
pub fn is_top_file(name: &str) -> bool {
    name == PICKS_FILE
        || name
            .strip_suffix(".json")
            .and_then(|stem| stem.split_once(DAMAGED))
            .is_some_and(|(of, at)| of == "picks" && !at.is_empty())
}

impl WorkflowStore {
    pub fn new(dir: PathBuf, reviews: PathBuf) -> Self {
        Self {
            dir,
            reviews,
            io: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.io.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `f` while nothing in the store changes (the backup copies files under it).
    pub fn with_lock<T>(&self, f: impl FnOnce() -> T) -> T {
        let _io = self.lock();
        f()
    }

    fn folder(&self, id: &str) -> Result<PathBuf, String> {
        if is_valid_chat_id(id) {
            Ok(self.dir.join(id))
        } else {
            Err("Invalid workflow id".to_owned())
        }
    }

    fn check_dir(&self) -> Result<bool, String> {
        check_store_dir(&self.dir, "workflows")
    }

    fn ids(&self) -> Result<Vec<String>, String> {
        if !self.check_dir()? {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(&self.dir)
            .map_err(|e| format!("The workflows folder could not be listed ({e})."))?
            .flatten()
        {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let folder = fs::symlink_metadata(entry.path())
                .is_ok_and(|m| m.is_dir() && !crate::win_fs::is_link(&m));
            if !folder {
                continue;
            }
            if name.strip_prefix(DELETING).is_some_and(is_valid_chat_id) {
                // A delete that was cut off.
                let _ = fs::remove_dir_all(entry.path());
            } else if is_valid_chat_id(&name) {
                out.push(name);
            }
        }
        Ok(out)
    }

    /// Every workflow, the last changed first.
    pub fn list(&self) -> Result<Vec<Entry>, String> {
        let _io = self.lock();
        let mut out: Vec<Entry> = self.ids()?.iter().filter_map(|id| self.entry(id)).collect();
        out.sort_by_key(|e| match e {
            Entry::Good(w) => std::cmp::Reverse(w.updated_at.clone()),
            Entry::Newer { .. } | Entry::Damaged { .. } => std::cmp::Reverse(String::new()),
        });
        Ok(out)
    }

    /// `None` for no folder, or an empty one (a create that was cut off before its first write).
    fn entry(&self, id: &str) -> Option<Entry> {
        let folder = self.dir.join(id);
        let path = folder.join(WORKFLOW_FILE);
        let damaged = |reason: String| {
            Some(Entry::Damaged {
                id: id.to_owned(),
                reason,
            })
        };
        let lost =
            "Its file could not be read, so it was moved aside and kept. Nothing replaced it.";
        match read_bytes(&path, MAX_BYTES).map(|bytes| Workflow::parse(&bytes)) {
            Ok(Ok(mut w)) => {
                id.clone_into(&mut w.id);
                Some(Entry::Good(Box::new(w)))
            }
            Ok(Err(Refusal::Newer(name))) => Some(Entry::Newer {
                id: id.to_owned(),
                name,
            }),
            Ok(Err(Refusal::Bad(_))) => damaged(match set_aside(&path) {
                Ok(()) => lost.to_owned(),
                Err(e) => format!("Its file could not be read. {e}"),
            }),
            Err(Problem::Io(e)) => damaged(format!(
                "Its file could not be opened ({e}). It was left as it is. Try again later."
            )),
            Err(_) => fs::read_dir(&folder)
                .is_ok_and(|mut d| d.next().is_some())
                .then(|| damaged(lost.to_owned()))
                .flatten(),
        }
    }

    fn open(&self, id: &str) -> Result<Workflow, String> {
        self.folder(id)?;
        if !self.check_dir()? {
            return Err(GONE.to_owned());
        }
        match self.entry(id) {
            Some(Entry::Good(w)) => Ok(*w),
            Some(Entry::Newer { name, .. }) => Err(Refusal::Newer(name).text()),
            Some(Entry::Damaged { reason, .. }) => {
                Err(format!("This workflow can’t be read. {reason}"))
            }
            None => Err(GONE.to_owned()),
        }
    }

    pub fn get(&self, id: &str) -> Result<Workflow, String> {
        let _io = self.lock();
        self.open(id)
    }

    fn write(&self, w: &Workflow) -> Result<(), String> {
        w.check()?;
        let bytes = serde_json::to_vec(w).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("This workflow is too big to save (the limit is 5 MB).".to_owned());
        }
        write_atomic(&self.dir.join(&w.id).join(WORKFLOW_FILE), &bytes)
            .map_err(|e| format!("The workflow could not be saved: {e}"))
    }

    /// Saves a new workflow under a new id. A name that is taken gets a number.
    pub fn add(&self, mut w: Workflow) -> Result<Workflow, String> {
        w.name = check_name(&w.name)?;
        let _io = self.lock();
        let ids = self.ids()?;
        if ids.len() >= MAX_WORKFLOWS {
            return Err(format!(
                "There are {MAX_WORKFLOWS} workflows already. Delete some first."
            ));
        }
        let names: BTreeSet<String> = ids
            .iter()
            .filter_map(|id| match self.entry(id) {
                Some(Entry::Good(w)) => Some(w.name.to_lowercase()),
                _ => None,
            })
            .collect();
        let base: String = w.name.chars().take(super::model::MAX_NAME - 5).collect();
        let mut n = 2;
        while names.contains(&w.name.to_lowercase()) {
            w.name = format!("{base} {n}");
            n += 1;
        }
        w.id = new_chat_id();
        w.created_at = now_iso();
        w.updated_at = w.created_at.clone();
        w.check()?;
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("The workflows folder could not be made ({e})."))?;
        self.check_dir()?;
        fs::create_dir(self.dir.join(&w.id))
            .map_err(|e| format!("The workflow could not be saved ({e})."))?;
        self.write(&w)?;
        Ok(w)
    }

    /// Saves the page's copy over a workflow that is still there. Its name and dates stay the
    /// store's, so a late save can't undo a rename.
    pub fn save(&self, mut w: Workflow) -> Result<Workflow, String> {
        let _io = self.lock();
        let mut before = self.open(&w.id)?;
        w.name.clone_from(&before.name);
        w.created_at.clone_from(&before.created_at);
        w.updated_at.clone_from(&before.updated_at);
        before.view = w.view.clone();
        // Looking around is not a change, so the list keeps its order.
        if w != before {
            w.updated_at = now_iso();
        }
        self.write(&w)?;
        Ok(w)
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<Workflow, String> {
        let name = check_name(name)?;
        let _io = self.lock();
        let mut w = self.open(id)?;
        w.name = name;
        w.updated_at = now_iso();
        self.write(&w)?;
        Ok(w)
    }

    /// Deletes a workflow with its runs, a damaged one too.
    pub fn delete(&self, id: &str) -> Result<(), String> {
        let folder = self.folder(id)?;
        let _io = self.lock();
        if !self.check_dir()? {
            return Err(GONE.to_owned());
        }
        match fs::symlink_metadata(&folder) {
            Ok(m) if m.is_dir() && !crate::win_fs::is_link(&m) => {}
            Ok(_) => {
                return Err("That workflow’s folder is a link, so it was left as it is.".to_owned());
            }
            Err(_) => return Err(GONE.to_owned()),
        }
        // Renamed first, so a delete that is cut off never looks like a damaged workflow.
        let going = self.dir.join(format!("{DELETING}{id}"));
        let _ = fs::remove_dir_all(&going);
        fs::rename(&folder, &going)
            .and_then(|()| fs::remove_dir_all(&going))
            .map_err(|e| format!("The workflow could not be deleted completely ({e})."))?;
        self.change_reviews(|all| {
            all.remove(id);
        })
    }

    pub fn size(&self, id: &str) -> u64 {
        self.folder(id)
            .ok()
            .and_then(|f| fs::read_dir(f).ok())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.metadata().ok())
            .filter(fs::Metadata::is_file)
            .map(|m| m.len())
            .sum()
    }

    /// Removes what interrupted saves left. Returns how many files.
    pub fn sweep_temp_files(&self, older_than: std::time::Duration) -> usize {
        let _io = self.lock();
        let Ok(ids) = self.ids() else { return 0 };
        ids.iter()
            .map(|id| observatory_chats::sweep_temp_files(&self.dir.join(id), older_than).len())
            .sum::<usize>()
            + if self.check_dir().unwrap_or(false) {
                observatory_chats::sweep_temp_files(&self.dir, older_than).len()
            } else {
                0
            }
    }

    // ---- runs --------------------------------------------------------------------------

    /// Keeps a run, and drops the oldest ones over the limits. Nothing is kept for a workflow
    /// that was deleted meanwhile.
    pub fn save_run(&self, workflow: &str, run: &str, record: &Value) -> Result<(), String> {
        let folder = self.folder(workflow)?;
        if !is_valid_chat_id(run) {
            return Err("Invalid run id".to_owned());
        }
        let mut stored = json!({ "format": RUN_FORMAT, "version": VERSION });
        for (key, value) in record.as_object().into_iter().flatten() {
            stored[key] = value.clone();
        }
        let bytes = record_bytes(stored, MAX_RECORD)?;
        let _io = self.lock();
        if !self.check_dir()? || !folder.join(WORKFLOW_FILE).is_file() {
            return Ok(());
        }
        write_atomic(&folder.join(format!("{RUN}{run}.json")), &bytes)
            .map_err(|e| format!("The run could not be kept: {e}"))?;
        let mut left = MAX_RUN_BYTES;
        for (n, (path, size)) in run_files(&folder).into_iter().enumerate() {
            if n > 0 && (n >= MAX_RUNS || size > left) {
                let _ = fs::remove_file(path);
            } else {
                left = left.saturating_sub(size);
            }
        }
        Ok(())
    }

    /// The kept runs of a workflow, the newest first: when, how it ended, how many requests.
    pub fn runs(&self, workflow: &str) -> Result<Vec<Value>, String> {
        self.last_runs(workflow, MAX_RUNS)
    }

    /// The same, at most `most` of them (each is read whole).
    pub fn last_runs(&self, workflow: &str, most: usize) -> Result<Vec<Value>, String> {
        let folder = self.folder(workflow)?;
        let _io = self.lock();
        if !self.check_dir()? {
            return Ok(Vec::new());
        }
        Ok(run_files(&folder)
            .into_iter()
            .filter_map(|(path, _)| {
                let r = read_ours(&path, RUN_FORMAT).ok()?;
                Some(json!({
                    "run": r["run"], "startedAt": r["startedAt"], "finishedAt": r["finishedAt"],
                    "outcome": r["outcome"], "error": r["error"],
                    "requests": r["requests"].as_array().map_or(0, Vec::len),
                }))
            })
            .take(most)
            .collect())
    }

    pub fn run(&self, workflow: &str, run: &str) -> Result<Value, String> {
        let folder = self.folder(workflow)?;
        if !is_valid_chat_id(run) {
            return Err("Invalid run id".to_owned());
        }
        let _io = self.lock();
        if !self.check_dir()? {
            return Err(GONE.to_owned());
        }
        let path = folder.join(format!("{RUN}{run}.json"));
        read_ours(&path, RUN_FORMAT).map_err(|problem| match problem {
            Problem::Missing => "That run is not kept any more.".to_owned(),
            Problem::Newer => "That run is from a newer version of Observatory.".to_owned(),
            Problem::Io(e) => format!("That run could not be opened ({e})."),
            Problem::Damaged => match set_aside(&path) {
                Ok(()) => "That run could not be read, so it was moved aside.".to_owned(),
                Err(e) => format!("That run could not be read. {e}"),
            },
        })
    }

    // ---- what I chose for boxes --------------------------------------------------------

    fn picks_locked(&self) -> Result<BTreeMap<String, Pick>, String> {
        if !self.check_dir()? {
            return Ok(BTreeMap::new());
        }
        let path = self.dir.join(PICKS_FILE);
        match read_ours(&path, PICKS_FORMAT) {
            Ok(v) => serde_json::from_value(v["picks"].clone()).or_else(|_| {
                set_aside(&path)?;
                Ok(BTreeMap::new())
            }),
            Err(Problem::Missing) => Ok(BTreeMap::new()),
            Err(Problem::Damaged) => {
                set_aside(&path)?;
                Ok(BTreeMap::new())
            }
            Err(Problem::Newer) => {
                Err("The chosen files are from a newer version of Observatory.".to_owned())
            }
            Err(Problem::Io(e)) => Err(format!("The chosen files could not be read ({e}).")),
        }
    }

    pub fn picks(&self) -> Result<BTreeMap<String, Pick>, String> {
        let _io = self.lock();
        self.picks_locked()
    }

    fn write_picks(&self, picks: &BTreeMap<String, Pick>) -> Result<(), String> {
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("The workflows folder could not be made ({e})."))?;
        self.check_dir()?;
        let bytes = serde_json::to_vec(
            &json!({ "format": PICKS_FORMAT, "version": VERSION, "picks": picks }),
        )
        .map_err(|e| e.to_string())?;
        write_atomic(&self.dir.join(PICKS_FILE), &bytes)
            .map_err(|e| format!("The choice could not be saved: {e}"))
    }

    /// Remembers a choice and returns its id. The same choice keeps its id.
    pub fn add_pick(&self, kind: PickKind, path: &str) -> Result<String, String> {
        let _io = self.lock();
        let mut picks = self.picks_locked()?;
        if let Some((id, _)) = picks.iter().find(|(_, p)| p.kind == kind && p.path == path) {
            return Ok(id.clone());
        }
        let id = new_chat_id();
        picks.insert(
            id.clone(),
            Pick {
                kind,
                path: path.to_owned(),
                added_at: now_iso(),
            },
        );
        self.write_picks(&picks)?;
        Ok(id)
    }

    /// Forgets choices no workflow names. Nothing is forgotten while a workflow can't be read.
    /// Called once, before the page has anything open.
    pub fn forget_unused_picks(&self) -> Result<(), String> {
        let _io = self.lock();
        let mut picks = self.picks_locked()?;
        if picks.is_empty() {
            return Ok(());
        }
        let mut named = BTreeSet::new();
        for id in self.ids()? {
            match self.entry(&id) {
                Some(Entry::Good(w)) => {
                    for b in &w.boxes {
                        for v in b.settings.values() {
                            named.extend(v["pick"].as_str().map(str::to_owned));
                        }
                    }
                }
                Some(_) => return Ok(()),
                None => {}
            }
        }
        let before = picks.len();
        picks.retain(|id, _| named.contains(id));
        if picks.len() == before {
            return Ok(());
        }
        self.write_picks(&picks)
    }

    // ---- what I agreed to --------------------------------------------------------------

    fn reviews_locked(&self) -> BTreeMap<String, Review> {
        // One that can't be read counts as no answers: every workflow asks again.
        read_ours(&self.reviews, REVIEWS_FORMAT)
            .ok()
            .and_then(|v| serde_json::from_value(v["workflows"].clone()).ok())
            .unwrap_or_default()
    }

    fn change_reviews(
        &self,
        change: impl FnOnce(&mut BTreeMap<String, Review>),
    ) -> Result<(), String> {
        let before = self.reviews_locked();
        let mut all = before.clone();
        change(&mut all);
        if all == before {
            return Ok(());
        }
        let bytes = serde_json::to_vec(
            &json!({ "format": REVIEWS_FORMAT, "version": VERSION, "workflows": all }),
        )
        .map_err(|e| e.to_string())?;
        write_atomic(&self.reviews, &bytes)
            .map_err(|e| format!("Your answer could not be saved: {e}"))
    }

    pub fn review(&self, id: &str) -> Review {
        let _io = self.lock();
        self.reviews_locked().remove(id).unwrap_or_default()
    }

    pub fn set_review(&self, id: &str, review: Review) -> Result<(), String> {
        let _io = self.lock();
        self.change_reviews(|all| {
            all.insert(id.to_owned(), review);
        })
    }
}

/// A run's record as it is written, in at most `max` bytes. One that is bigger has its long texts
/// cut, and in the end keeps only when it ran and how it ended. It then says `cut`.
fn record_bytes(mut record: Value, max: usize) -> Result<Vec<u8>, String> {
    let write = |record: &Value| serde_json::to_vec(record).map_err(|e| e.to_string());
    // Never so short that an id or a time is cut.
    let mut shorter = [2_000, 200, 60].into_iter();
    loop {
        let bytes = write(&record)?;
        if bytes.len() <= max {
            return Ok(bytes);
        }
        drop(bytes);
        record["cut"] = json!(true);
        if let Some(most) = shorter.next() {
            super::live::cut_texts(&mut record, most);
        } else {
            for (part, empty) in [
                ("requests", json!([])),
                ("log", json!([])),
                ("boxes", json!({})),
            ] {
                record[part] = empty;
            }
            return write(&record);
        }
    }
}

/// The run files of a workflow's folder with their sizes, the newest first.
fn run_files(folder: &Path) -> Vec<(PathBuf, u64)> {
    let mut files: Vec<(std::time::SystemTime, PathBuf, u64)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| run_id(&e.file_name().to_string_lossy()).is_some())
        .filter_map(|e| {
            let m = fs::symlink_metadata(e.path()).ok()?;
            let plain = m.is_file() && !crate::win_fs::is_link(&m);
            plain.then(|| {
                (
                    m.modified().unwrap_or(std::time::UNIX_EPOCH),
                    e.path(),
                    m.len(),
                )
            })
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    files.into_iter().map(|(_, p, n)| (p, n)).collect()
}
