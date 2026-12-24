//! What the Workflows page asks for: the saved workflows, choosing files for boxes, and the one
//! run there can be.

use super::boxes;
use super::catalogue::{self, Field};
use super::files;
use super::graph::{Plan, Planned, Problem, title_of};
use super::live::{Answer, Emit, Live};
use super::model::{self, Workflow};
use super::review;
use super::run::{Cache, Env, Given, Run};
use super::store::{Entry, Pick, PickKind, Review, WorkflowStore};
use super::templates;
use crate::data::picker::{FolderPicker, Purpose};
use crate::remote_ollama::is_connected;
use observatory_chats::now_iso;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Once, OnceLock, PoisonError};
use std::time::{Duration, Instant};

const BUSY: &str = "A workflow is running already. Stop it or wait for it to finish.";
const NO_DIALOG: &str = "The file dialog is not available.";
const ENDING: &str = "json";
/// The longest value I may give for a variable or an answer.
const MAX_GIVEN: usize = model::MAX_TEXT;

pub struct WorkflowService {
    store: Arc<WorkflowStore>,
    env: Env,
    picker: OnceLock<Arc<dyn FolderPicker>>,
    emit: OnceLock<Emit>,
    cache: Mutex<Cache>,
    /// The run there is, or the last one since the app started.
    live: Mutex<Option<Arc<Live>>>,
    /// Set while a run's thread works, so exit can wait for its last save.
    running: Mutex<bool>,
    tidied: Once,
}

/// Asked for by Run.
#[derive(Clone, Debug, Default)]
pub struct Start {
    pub id: String,
    /// Run from this box.
    pub from: Option<String>,
    pub variables: HashMap<String, Value>,
    /// The abilities I said yes to in the dialog, when it was shown.
    pub agreed: Option<BTreeSet<String>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Frees the run's place even when it panics.
struct Working<'a>(&'a WorkflowService);

impl Drop for Working<'_> {
    fn drop(&mut self) {
        *lock(&self.0.running) = false;
    }
}

impl WorkflowService {
    pub fn new(dir: PathBuf, reviews: PathBuf, env: Env) -> Self {
        Self {
            store: Arc::new(WorkflowStore::new(dir, reviews)),
            env,
            picker: OnceLock::new(),
            emit: OnceLock::new(),
            cache: Mutex::default(),
            live: Mutex::default(),
            running: Mutex::default(),
            tidied: Once::new(),
        }
    }

    pub fn set_picker(&self, picker: Arc<dyn FolderPicker>) {
        let _ = self.picker.set(picker);
    }

    pub fn set_emit(&self, emit: Emit) {
        let _ = self.emit.set(emit);
    }

    pub fn store(&self) -> Arc<WorkflowStore> {
        Arc::clone(&self.store)
    }

    fn live(&self) -> Option<Arc<Live>> {
        lock(&self.live).clone()
    }

    /// Whether a run is going (a model test waits for none).
    pub fn is_busy(&self) -> bool {
        *lock(&self.running)
    }

    // ---- the list ----------------------------------------------------------------------

    pub fn list(&self) -> Result<Value, String> {
        self.tidied.call_once(|| {
            let _ = self.store.forget_unused_picks();
        });
        let workflows: Vec<Value> = self
            .store
            .list()?
            .iter()
            .map(|entry| match entry {
                Entry::Good(w) => json!({
                    "id": w.id, "name": w.name, "description": w.description, "state": "ok",
                    "createdAt": w.created_at, "updatedAt": w.updated_at,
                    "boxes": w.boxes.len(), "bytes": self.store.size(&w.id),
                    "lastRun": self.store.last_runs(&w.id, 1).ok().and_then(|r| r.into_iter().next()),
                }),
                Entry::Newer { id, name } => json!({
                    "id": id, "name": name, "state": "newer", "bytes": self.store.size(id),
                    "reason": "Made by a newer version of Observatory. It can’t be opened here.",
                }),
                Entry::Damaged { id, reason } => json!({
                    "id": id, "name": "A damaged workflow", "state": "damaged",
                    "bytes": self.store.size(id), "reason": reason,
                }),
            })
            .collect();
        Ok(json!({
            "workflows": workflows, "templates": templates::list(), "running": self.status(),
        }))
    }

    /// One workflow with what its chosen files are, for the editor.
    pub fn get(&self, id: &str) -> Result<Value, String> {
        let w = self.store.get(id)?;
        Ok(json!({ "workflow": w, "picks": self.picks_of(&w)?, "runs": self.store.runs(id)? }))
    }

    fn picks_of(&self, w: &Workflow) -> Result<Value, String> {
        let all = self.store.picks()?;
        let mut out = json!({});
        for id in w
            .boxes
            .iter()
            .flat_map(|b| b.settings.values())
            .filter_map(|v| v["pick"].as_str())
        {
            if let Some(p) = all.get(id) {
                out[id] = json!({ "kind": p.kind, "path": p.path, "name": name_of(&p.path) });
            }
        }
        Ok(out)
    }

    /// A new workflow, empty or from a template.
    pub fn create(&self, name: &str, template: Option<&str>) -> Result<Value, String> {
        let mut w = match template {
            Some(id) => templates::get(id).ok_or("There is no such template.")?,
            None => Workflow::new(name),
        };
        if !name.trim().is_empty() {
            name.clone_into(&mut w.name);
        }
        let w = self.store.add(w)?;
        self.get(&w.id)
    }

    pub fn save(&self, workflow: Value) -> Result<Value, String> {
        let w = Workflow::from_value(workflow).map_err(|e| e.text())?;
        let w = self.store.save(w)?;
        Ok(json!({ "updatedAt": w.updated_at }))
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<Value, String> {
        let w = self.store.rename(id, name)?;
        Ok(json!({ "name": w.name, "updatedAt": w.updated_at }))
    }

    pub fn duplicate(&self, id: &str) -> Result<Value, String> {
        let mut w = self.store.get(id)?;
        w.name = format!(
            "{} copy",
            w.name.chars().take(model::MAX_NAME - 5).collect::<String>()
        );
        let from = self.store.review(id);
        let w = self.store.add(w)?;
        // A copy of one that never ran is as unknown as that one.
        if from.imported && from.agreed.is_none() {
            self.store.set_review(&w.id, from)?;
        }
        Ok(json!({ "id": w.id, "name": w.name }))
    }

    fn not_running(&self, id: Option<&str>) -> Result<(), String> {
        let this = self
            .live()
            .is_some_and(|l| id.is_none_or(|id| l.workflow == id));
        if self.is_busy() && this {
            Err("It is running now. Stop it first, then try again.".to_owned())
        } else {
            Ok(())
        }
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        self.not_running(Some(id))?;
        self.store.delete(id)?;
        let mut live = lock(&self.live);
        if live.as_ref().is_some_and(|l| l.workflow == id) {
            *live = None;
        }
        Ok(())
    }

    /// Deletes every workflow, those that can't be read too. Returns how many.
    pub fn delete_all(&self) -> Result<usize, String> {
        self.not_running(None)?;
        let mut deleted = 0;
        for entry in self.store.list()? {
            let id = match &entry {
                Entry::Good(w) => &w.id,
                Entry::Newer { id, .. } | Entry::Damaged { id, .. } => id,
            };
            self.delete(id)?;
            deleted += 1;
        }
        *lock(&self.cache) = Cache::default();
        self.store.forget_unused_picks()?;
        Ok(deleted)
    }

    // ---- files in and out --------------------------------------------------------------

    fn picker(&self) -> Result<&Arc<dyn FolderPicker>, String> {
        self.picker.get().ok_or_else(|| NO_DIALOG.to_owned())
    }

    /// Asks for a workflow file and adds it. `null` when cancelled. Nothing in it runs.
    pub fn import(&self) -> Result<Value, String> {
        let Some(path) = self
            .picker()?
            .pick_file("Choose a workflow file", &[ENDING], None)
        else {
            return Ok(Value::Null);
        };
        let (_, text) = files::read_file(&path, model::MAX_BYTES)
            .map_err(|e| format!("The file could not be read. {e}"))?;
        self.import_text(&text)
    }

    pub fn import_text(&self, text: &str) -> Result<Value, String> {
        let mut w = Workflow::parse(text.as_bytes()).map_err(|e| e.text())?;
        let dropped = strip(&mut w);
        let unknown: BTreeSet<&str> = w
            .boxes
            .iter()
            .filter(|b| catalogue::find(&b.kind).is_none())
            .map(|b| b.kind.as_str())
            .collect();
        let unknown = json!(unknown);
        let w = self.store.add(w)?;
        self.store.set_review(
            &w.id,
            Review {
                imported: true,
                agreed: None,
            },
        )?;
        Ok(json!({ "id": w.id, "name": w.name, "choices": dropped, "unknown": unknown }))
    }

    /// Asks where, and writes the workflow there without anything about this PC. `null` when
    /// cancelled.
    pub fn export(&self, id: &str) -> Result<Value, String> {
        let mut w = self.store.get(id)?;
        strip(&mut w);
        w.id = String::new();
        let safe: String = w
            .name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || " -_".contains(c) {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let Some(path) = self
            .picker()?
            .pick_save("Save the workflow as", &format!("{}.{ENDING}", safe.trim()))
        else {
            return Ok(Value::Null);
        };
        let mut text = serde_json::to_string_pretty(&w).map_err(|e| e.to_string())?;
        // Set out to be read, unless that alone would make it too big to import again.
        if text.len() as u64 > model::MAX_BYTES {
            text = serde_json::to_string(&w).map_err(|e| e.to_string())?;
        }
        let name = files::write(&path, &text, files::How::Replace)
            .map_err(|e| format!("It was not saved. {e}"))?;
        Ok(json!({ "name": name }))
    }

    /// Asks for a file, a folder or a place to save, checks it and remembers it. The page gets
    /// an id for it. `null` when cancelled.
    pub fn pick(&self, kind: PickKind, suggest: &str) -> Result<Value, String> {
        let picker = self.picker()?;
        let picked = match kind {
            PickKind::File => picker.pick_files("Choose a text file").into_iter().next(),
            PickKind::Folder => picker.pick(Purpose::Knowledge, "Choose a folder to read", None),
            PickKind::Save => {
                let name = if suggest.trim().is_empty() {
                    "Result.md"
                } else {
                    suggest
                };
                picker.pick_save("Choose where this box saves", name)
            }
        };
        let Some(path) = picked else {
            return Ok(Value::Null);
        };
        let path = match kind {
            PickKind::File => {
                crate::dev::policy::check_file_to_read(&path)
                    .map_err(|e| format!("This file can’t be used. {e}"))?
                    .0
            }
            PickKind::Folder => PathBuf::from(
                crate::dev::policy::check_path_text(&path)
                    .and_then(|p| crate::dev::policy::check_folder_to_allow(&p.to_string_lossy()))
                    .map_err(|e| format!("This folder can’t be used. {e}"))?,
            ),
            PickKind::Save => {
                let (folder, name) = files::check_target(&path)
                    .map_err(|e| format!("A box can’t save there. {e}"))?;
                Path::new(&folder).join(name)
            }
        };
        let path = path.to_string_lossy().into_owned();
        let id = self.store.add_pick(kind, &path)?;
        Ok(json!({ "id": id, "kind": kind, "path": path, "name": name_of(&path) }))
    }

    // ---- running -----------------------------------------------------------------------

    /// What the workflow can do, whether I was asked about it, and which variables it wants.
    pub fn review(&self, id: &str) -> Result<Value, String> {
        let w = self.store.get(id)?;
        let models = review::models(&w, &self.env);
        let plan = Plan::build(&w, None).ok();
        let picks = self.store.picks()?;
        let abilities = review::abilities(&w, &picks, &self.env, &models, plan.as_ref());
        let known = self.store.review(id);
        Ok(json!({
            "abilities": abilities, "imported": known.imported && known.agreed.is_none(),
            "ask": review::must_ask(&known, &review::keys(&abilities)),
        }))
    }

    /// What can be told to be wrong with a box before anything runs.
    fn check(&self, p: &Planned, picks: &BTreeMap<String, Pick>) -> Result<(), String> {
        boxes::check(p, picks)?;
        let chat = p.settings.text("chat");
        if p.node.kind == "chat" && !chat.is_empty() {
            self.env.chat.check_workflow_target(chat)?;
        }
        Ok(())
    }

    /// Starts a run. Returns `{ run }`, or what stands in the way: `{ problems }` with the boxes
    /// to mark, or `{ review }` when I have to agree first.
    pub fn start(self: &Arc<Self>, start: Start) -> Result<Value, String> {
        if self.is_busy() {
            return Err(BUSY.to_owned());
        }
        let w = self.store.get(&start.id)?;
        let picks = self.store.picks()?;
        let refuse = |problems: Vec<Problem>| Ok(json!({ "problems": problems }));
        let plan = match Plan::build(&w, start.from.as_deref()) {
            Ok(plan) => plan,
            Err(problems) => return refuse(problems),
        };
        let wrong: Vec<Problem> = plan
            .nodes
            .iter()
            .filter_map(|p| Some(Problem::at(&p.node, self.check(p, &picks).err()?)))
            .collect();
        if !wrong.is_empty() {
            return refuse(wrong);
        }
        let models = review::models(&w, &self.env);
        if let Err(problems) = review::check_remote(&plan, &models) {
            return refuse(problems);
        }
        for value in start.variables.values() {
            if value
                .as_str()
                .is_some_and(|s| s.chars().count() > MAX_GIVEN)
                || !(value.is_string() || value.is_number() || value.is_boolean())
            {
                return Err("A value for this run is too long or is not a value.".to_owned());
            }
        }
        // The question comes last, so I am only asked about a run that can start.
        // About the whole workflow, also when only a part of it runs now.
        let whole = Plan::build(&w, None).ok();
        let abilities = review::abilities(
            &w,
            &picks,
            &self.env,
            &models,
            Some(whole.as_ref().unwrap_or(&plan)),
        );
        let keys = review::keys(&abilities);
        let known = self.store.review(&w.id);
        if review::must_ask(&known, &keys) {
            if start.agreed.as_ref() != Some(&keys) {
                return Ok(json!({ "review": {
                    "abilities": abilities, "imported": known.imported && known.agreed.is_none(),
                } }));
            }
            self.store.set_review(
                &w.id,
                Review {
                    imported: known.imported,
                    agreed: Some(keys),
                },
            )?;
        }

        {
            let mut running = lock(&self.running);
            if *running {
                return Err(BUSY.to_owned());
            }
            *running = true;
        }
        let waiting: Vec<String> = plan.nodes.iter().map(|n| n.node.id.clone()).collect();
        let emit = self.emit.get().cloned().unwrap_or_else(|| Arc::new(|_| {}));
        let live = Arc::new(Live::new(&w.id, &w.name, &waiting, emit));
        *lock(&self.live) = Some(Arc::clone(&live));
        live.begin();
        let run = live.run.clone();
        let given = Given {
            picks,
            variables: start.variables,
            models,
        };
        let service = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("workflow-run".to_owned())
            .spawn(move || {
                let _working = Working(&service);
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    service.work(&plan, &live, &given);
                }));
                if done.is_err() {
                    live.finish(
                        "failed",
                        Some("The run stopped unexpectedly. The log file has the details."),
                    );
                }
                service.keep(&live);
            });
        if let Err(e) = spawned {
            *lock(&self.running) = false;
            *lock(&self.live) = None;
            return Err(format!("The run could not start: {e}"));
        }
        Ok(json!({ "run": run }))
    }

    fn keep(&self, live: &Live) {
        if let Err(e) = self
            .store
            .save_run(&live.workflow, &live.run, &live.to_record())
        {
            live.log(None, "warn", &e);
        }
    }

    fn work(&self, plan: &Plan, live: &Live, given: &Given) {
        let began = Instant::now();
        crate::applog::info("workflow: run started");
        let keep = || self.keep(live);
        let result = Run::new(&self.env, plan, live, given, &self.cache, &keep).whole();
        let outcome = match &result {
            Ok(()) => "done",
            Err(broke) if broke.fail == boxes::Fail::Stopped => "stopped",
            Err(_) => "failed",
        };
        let error = result.err().and_then(|broke| match broke.fail {
            boxes::Fail::Stopped => None,
            boxes::Fail::Error(why) | boxes::Fail::Limit(why) => Some(format!(
                "“{}”: {why}",
                title_of(&plan.nodes[broke.node].node)
            )),
        });
        // Counts and times only: never a name, a path or a text.
        crate::applog::info(&format!(
            "workflow: run {outcome}, {} boxes, {} ms",
            plan.nodes.len(),
            began.elapsed().as_millis()
        ));
        live.finish(outcome, error.as_deref());
    }

    /// Stops the run. `false` when there is none.
    pub fn stop(&self) -> bool {
        let busy = self.is_busy();
        if let Some(live) = self.live().filter(|_| busy) {
            live.cancel.cancel();
        }
        busy
    }

    /// Stops the run and waits until it has saved, for exit. Whether one was running, and
    /// whether it ended in time.
    pub fn stop_and_wait(&self, wait: Duration) -> (bool, bool) {
        if !self.stop() {
            return (false, true);
        }
        let until = Instant::now() + wait;
        while self.is_busy() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        (true, !self.is_busy())
    }

    /// The run there is, or the last one: `null` when there was none since the app started.
    pub fn status(&self) -> Value {
        self.live().map_or(Value::Null, |l| l.snapshot())
    }

    pub fn answer(&self, ask: &str, yes: bool, text: &str) -> Result<bool, String> {
        if text.chars().count() > MAX_GIVEN {
            return Err("That text is too long.".to_owned());
        }
        Ok(self.live().is_some_and(|l| {
            l.answer(
                ask,
                Answer {
                    yes,
                    text: text.to_owned(),
                },
            )
        }))
    }

    /// A run with every request it made, from memory while it is the last one.
    pub fn record(&self, workflow: &str, run: &str) -> Result<Value, String> {
        match self
            .live()
            .filter(|l| l.run == run && l.workflow == workflow)
        {
            Some(live) => Ok(live.to_record()),
            None => self.store.run(workflow, run),
        }
    }
}

fn name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned())
}

/// Takes out what belongs to one PC: chosen files and folders, collections, chats, and models on
/// another computer or a server of my own (their id is made from its address). Returns how many were taken out.
fn strip(w: &mut Workflow) -> usize {
    let mut taken = 0;
    for b in &mut w.boxes {
        for s in catalogue::find(&b.kind).map_or(&[][..], |k| k.settings) {
            let Some(value) = b.settings.get(s.id) else {
                continue;
            };
            let local = match s.field {
                Field::File | Field::Folder | Field::Save | Field::Collections | Field::Chat => {
                    *value != s.field.default_value()
                }
                Field::Model => value.as_str().is_some_and(is_connected),
                _ => false,
            };
            if local {
                b.settings.remove(s.id);
                taken += 1;
            }
        }
        // A box that is not known here may name a choice too.
        b.settings.retain(|_, v| v.get("pick").is_none());
    }
    w.updated_at = now_iso();
    taken
}
