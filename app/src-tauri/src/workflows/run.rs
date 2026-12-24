//! Running a plan: one box at a time, in order, on the run's own thread.
//!
//! - A box runs when everything wired into it arrived. When something did not (a branch not
//!   taken, an item left out), the box is skipped, and so is what needs it. Merge runs when
//!   anything arrived.
//! - The result of a slow box is remembered by what went in ([`Cache`]), so running again asks a
//!   model only where something changed.
//! - A loop runs its body once for each item, up to its limit.
//! - The first box that fails ends the run, unless a loop around it leaves failed items out.
//!   A limit for one run ([`Cap`], [`MAX_STEPS`]) ends it in any case.

use super::boxes::{self, Ctx, Fail, Outputs, is_ai};
use super::catalogue::Kind;
use super::graph::{LOOP, Plan, RESULT};
use super::live::{Live, State};
use super::review::Models;
use super::store::Pick;
use super::value::{Val, coerce, refused, size};
use crate::chat::service::ChatService;
use crate::game_mode::GameMode;
use crate::knowledge::KnowledgeService;
use crate::retrieval::hash;
use observatory_chats::SettingsStore;
use observatory_ollama::{OllamaClient, StreamConfig};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Boxes one run may start, counting each time round a loop.
pub const MAX_STEPS: usize = 50_000;
/// Requests to models one run may make. An answer that is used again is none.
pub const MAX_ASKED: usize = 500;
/// Chats one run may start.
pub const MAX_NEW_CHATS: usize = 50;
/// Files one run may write and texts it may add to a chat, together. Each time counts.
pub const MAX_WRITES: usize = 500;
/// Everything on the wires at once.
const MAX_HELD: usize = 256 * 1024 * 1024;
const CACHE_BYTES: usize = 64 * 1024 * 1024;
const KEEP_EVERY: Duration = Duration::from_secs(5);

/// What the boxes use.
pub struct Env {
    pub settings: Arc<SettingsStore>,
    pub client: OllamaClient,
    pub game: Arc<GameMode>,
    pub chat: Arc<ChatService>,
    pub knowledge: Arc<KnowledgeService>,
    pub stream: StreamConfig,
}

/// What a run may do only so many times, so a loop that got out of hand ends by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    Ask,
    NewChat,
    Write,
}

/// How often a run did what is limited.
#[derive(Default)]
pub struct Spent {
    asked: AtomicUsize,
    chats: AtomicUsize,
    writes: AtomicUsize,
}

impl Spent {
    /// Counts one more, just before it is done, or says that the run may not.
    pub fn take(&self, cap: Cap) -> Result<(), Fail> {
        let (count, most, what) = match cap {
            Cap::Ask => (&self.asked, MAX_ASKED, "asked a model"),
            Cap::NewChat => (&self.chats, MAX_NEW_CHATS, "started a new chat"),
            Cap::Write => (
                &self.writes,
                MAX_WRITES,
                "written to a file or added to a chat",
            ),
        };
        if count.fetch_add(1, Ordering::Relaxed) < most {
            return Ok(());
        }
        Err(Fail::Limit(format!(
            "This run has {what} {most} times, which is the most one run may. Loop over fewer things."
        )))
    }
}

/// What a run was started with.
pub struct Given {
    pub picks: BTreeMap<String, Pick>,
    /// Values for Variable boxes.
    pub variables: HashMap<String, Value>,
    /// Which model each model setting meant when I agreed to the run.
    pub models: Models,
}

/// Results by what they were made from. In memory only; the least used go first.
#[derive(Default)]
pub struct Cache {
    entries: HashMap<String, (Outputs, usize, u64)>,
    bytes: usize,
    clock: u64,
}

impl Cache {
    fn get(&mut self, key: &str) -> Option<Outputs> {
        self.clock += 1;
        let clock = self.clock;
        self.entries.get_mut(key).map(|(outputs, _, used)| {
            *used = clock;
            outputs.clone()
        })
    }

    fn put(&mut self, key: String, outputs: &Outputs) {
        let bytes = bytes_of(outputs) + key.len();
        if bytes > CACHE_BYTES / 4 {
            return;
        }
        self.clock += 1;
        if let Some((_, old, _)) = self
            .entries
            .insert(key, (outputs.clone(), bytes, self.clock))
        {
            self.bytes -= old;
        }
        self.bytes += bytes;
        while self.bytes > CACHE_BYTES {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some((_, old, _)) = self.entries.remove(&oldest) {
                self.bytes -= old;
            }
        }
    }
}

fn bytes_of(outputs: &Outputs) -> usize {
    outputs.values().map(|v| size(&v.v)).sum()
}

/// A box that ended the run (or its turn of a loop).
#[derive(Debug)]
pub struct Broke {
    pub node: usize,
    pub fail: Fail,
}

pub struct Run<'a> {
    pub env: &'a Env,
    pub plan: &'a Plan,
    pub live: &'a Live,
    pub given: &'a Given,
    pub cache: &'a Mutex<Cache>,
    /// Saves the record so far.
    pub keep: &'a dyn Fn(),
    out: Vec<Option<Outputs>>,
    held: usize,
    steps: usize,
    kept: Instant,
}

impl<'a> Run<'a> {
    pub fn new(
        env: &'a Env,
        plan: &'a Plan,
        live: &'a Live,
        given: &'a Given,
        cache: &'a Mutex<Cache>,
        keep: &'a dyn Fn(),
    ) -> Self {
        Self {
            env,
            plan,
            live,
            given,
            cache,
            keep,
            out: vec![None; plan.nodes.len()],
            held: 0,
            steps: 0,
            kept: Instant::now(),
        }
    }

    pub fn whole(&mut self) -> Result<(), Broke> {
        let plan = self.plan;
        self.scope(&plan.order)
    }

    fn put(&mut self, i: usize, outputs: Option<Outputs>) {
        if let Some(old) = self.out[i].take() {
            self.held -= bytes_of(&old);
        }
        if let Some(new) = &outputs {
            self.held += bytes_of(new);
        }
        self.out[i] = outputs;
    }

    fn scope(&mut self, order: &[usize]) -> Result<(), Broke> {
        for &i in order {
            if let Err(fail) = self.one(i) {
                let broke = match fail {
                    Stop::Here(fail) => {
                        self.mark(i, &fail);
                        Broke { node: i, fail }
                    }
                    Stop::Inside(broke) => {
                        self.mark(i, &Fail::Stopped);
                        broke
                    }
                };
                return Err(broke);
            }
        }
        Ok(())
    }

    fn mark(&self, i: usize, fail: &Fail) {
        let id = &self.plan.nodes[i].node.id;
        match fail {
            Fail::Stopped => self.live.set(id, State::Stopped, json!({ "note": null })),
            Fail::Error(why) | Fail::Limit(why) => {
                self.live
                    .set(id, State::Failed, json!({ "error": why, "note": null }));
                self.live.log(Some(id), "error", why);
            }
        }
    }

    /// Runs one box, or skips it.
    fn one(&mut self, i: usize) -> Result<(), Stop> {
        if self.live.cancel.is_cancelled() {
            return Err(Fail::Stopped.into());
        }
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return Err(Fail::Limit(format!(
                "This run has started {MAX_STEPS} boxes, which is the most one run may. Loop over fewer things."
            ))
            .into());
        }
        let Some(inputs) = self.gather(i)? else {
            self.skip(i);
            return Ok(());
        };
        if self.plan.nodes[i].node.kind == LOOP {
            self.go_round(i, &inputs)
        } else {
            self.box_(i, inputs)
        }
    }

    /// Marks a box as skipped, and for a loop everything in it.
    fn skip(&mut self, i: usize) {
        self.put(i, None);
        self.live
            .set(&self.plan.nodes[i].node.id, State::Skipped, json!({}));
        for &inner in self.plan.bodies.get(&i).into_iter().flatten() {
            self.skip(inner);
        }
    }

    /// What arrived, as each input takes it. `None` when something the box needs did not.
    fn gather(&self, i: usize) -> Result<Option<BTreeMap<String, Arc<Val>>>, Fail> {
        let planned = &self.plan.nodes[i];
        let merge = planned.node.kind == "merge";
        let mut inputs = BTreeMap::new();
        for (socket, (from, out)) in &planned.from {
            if planned.node.kind == LOOP && socket == RESULT {
                continue;
            }
            let Some(value) = self.out[*from].as_ref().and_then(|o| o.get(out)) else {
                if merge {
                    continue;
                }
                return Ok(None);
            };
            let (label, kind) = planned
                .sockets
                .input(socket)
                .map_or(("", Kind::Any), |s| (s.label.as_str(), s.kind));
            let value = if kind == Kind::Any || super::value::kind_of(&value.v) == kind {
                Arc::clone(value)
            } else {
                let v = coerce(value.v.clone(), kind)
                    .map_err(|why| Fail::Error(format!("“{label}” can’t be used: {why}.")))?;
                Arc::new(Val { v, ..**value })
            };
            inputs.insert(socket.clone(), value);
        }
        Ok((!merge || !inputs.is_empty()).then_some(inputs))
    }

    fn box_(&mut self, i: usize, inputs: BTreeMap<String, Arc<Val>>) -> Result<(), Stop> {
        let planned = &self.plan.nodes[i];
        let id = planned.node.id.as_str();
        self.live.start(id);
        let began = Instant::now();
        let ctx = Ctx {
            env: self.env,
            live: self.live,
            planned,
            inputs,
            picks: &self.given.picks,
            variables: &self.given.variables,
            models: &self.given.models,
        };
        let key = boxes::salt(&ctx).map(|salt| key_of(&ctx, &salt));
        let remembered = key
            .as_ref()
            .filter(|_| !self.plan.forced.contains(&i))
            .and_then(|key| self.cache().get(key));
        let reused = remembered.is_some();
        let outputs = match remembered {
            Some(outputs) => outputs,
            None => {
                let outputs = boxes::run(&ctx)?;
                if let Some(why) = outputs.values().find_map(|v| refused(&v.v)) {
                    return Err(Fail::Error(why.to_owned()).into());
                }
                if let Some(key) = key {
                    self.cache().put(key, &outputs);
                }
                outputs
            }
        };
        let mut more = json!({
            "outputs": Live::outputs(&outputs),
            "ms": u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX),
        });
        if reused {
            if let Some(text) = outputs.get("text").filter(|_| is_ai(&planned.node.kind)) {
                more["text"] = json!(text.text().chars().take(20_000).collect::<String>());
            }
            more["note"] = json!(if is_ai(&planned.node.kind) {
                "last answer used again"
            } else {
                "last result used again"
            });
        }
        let state = if reused { State::Reused } else { State::Done };
        self.live.set(id, state, more);
        self.put(i, Some(outputs));
        if self.held > MAX_HELD {
            return Err(Fail::Error(
                "The values in this run take too much memory. Use less text at once.".to_owned(),
            )
            .into());
        }
        if is_ai(&planned.node.kind) && self.kept.elapsed() > KEEP_EVERY {
            self.kept = Instant::now();
            (self.keep)();
        }
        Ok(())
    }

    fn cache(&self) -> std::sync::MutexGuard<'a, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn clear(&mut self, body: &[usize]) {
        for &i in body {
            self.put(i, None);
            if let Some(inner) = self.plan.bodies.get(&i) {
                self.clear(inner);
            }
        }
    }

    fn go_round(&mut self, i: usize, inputs: &BTreeMap<String, Arc<Val>>) -> Result<(), Stop> {
        let plan = self.plan;
        let planned = &plan.nodes[i];
        let id = planned.node.id.as_str();
        self.live.start(id);
        let list = inputs
            .get("list")
            .ok_or_else(|| Fail::Error("It did not get a list.".to_owned()))?;
        let items = list
            .v
            .as_array()
            .ok_or_else(|| Fail::Error("It did not get a list.".to_owned()))?;
        let most = planned.settings.count("most").max(1);
        let times = items.len().min(most);
        if items.len() > most {
            self.live.log(
                Some(id),
                "warn",
                &format!(
                    "The list has {} things and this loop takes at most {most}, so {} were left out.",
                    items.len(),
                    items.len() - most
                ),
            );
        }
        let body = plan.bodies.get(&i).map_or(&[][..], Vec::as_slice);
        if times == 0 {
            for &inner in body {
                self.skip(inner);
            }
        }
        let leave_out = planned.settings.text("failed") == "skip";
        let mut results: Vec<Arc<Val>> = Vec::new();
        for (n, item) in items.iter().take(times).enumerate() {
            self.live.set(
                id,
                State::Running,
                json!({ "progress": { "done": n, "of": times } }),
            );
            self.clear(body);
            let item = Val::from(item.clone(), [list.as_ref()]);
            let number = Val::from(n + 1, [list.as_ref()]);
            let outputs = boxes::outputs([("item", item), ("number", number)]);
            self.put(i, Some(outputs));
            match self.scope(body) {
                Ok(()) => {}
                Err(Broke {
                    fail: Fail::Error(_),
                    node,
                }) if leave_out => {
                    self.live.log(
                        Some(id),
                        "warn",
                        &format!(
                            "Number {} was left out, because “{}” failed.",
                            n + 1,
                            plan.nodes[node].title()
                        ),
                    );
                    continue;
                }
                Err(broke) => return Err(Stop::Inside(broke)),
            }
            // A result that did not arrive (its branch was not taken) leaves the item out.
            let result = planned
                .from
                .get(RESULT)
                .and_then(|(from, out)| self.out[*from].as_ref()?.get(out));
            results.extend(result.cloned());
        }
        self.clear(body);
        let values: Vec<Value> = results.iter().map(|v| v.v.clone()).collect();
        let parts = results.iter().map(Arc::as_ref).chain([list.as_ref()]);
        let all = Val::from(values, parts);
        if let Some(why) = refused(&all.v) {
            return Err(Fail::Error(why.to_owned()).into());
        }
        let outputs = boxes::outputs([("results", all)]);
        self.live.set(
            id,
            State::Done,
            json!({
                "progress": { "done": times, "of": times }, "outputs": Live::outputs(&outputs),
            }),
        );
        self.put(i, Some(outputs));
        Ok(())
    }
}

/// Whether the box itself failed, or one inside it (a loop) that is marked already.
enum Stop {
    Here(Fail),
    Inside(Broke),
}

impl From<Fail> for Stop {
    fn from(fail: Fail) -> Self {
        Self::Here(fail)
    }
}

fn key_of(ctx: &Ctx<'_>, salt: &str) -> String {
    let inputs: Vec<Value> = ctx
        .inputs
        .iter()
        .map(|(socket, v)| json!([socket, hash(v.v.to_string().as_bytes()), v.typed, v.private]))
        .collect();
    let all = json!([
        ctx.planned.node.kind,
        ctx.planned.settings.to_json(),
        inputs,
        salt
    ]);
    hash(all.to_string().as_bytes())
}
