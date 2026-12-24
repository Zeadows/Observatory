//! What the page sees of a run. The run writes here; the page gets each change as an event and
//! can ask for the whole state when it opens part way through ([`Live::snapshot`]).
//!
//! Every event has a number, and a snapshot has the number of the last one in it, so a page that
//! asks and listens at once can drop what it already has. Streamed text is sent in small bundles.

use super::run::Spent;
use super::value::{Val, size};
use observatory_chats::{new_chat_id, now_iso};
use observatory_ollama::CancelToken;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Sends an event to the page.
pub type Emit = Arc<dyn Fn(Value) + Send + Sync>;

const BUNDLE: Duration = Duration::from_millis(60);
const LOG_LINES: usize = 500;
/// The end of a streamed text kept for a page that opens part way through.
const STREAM_KEPT: usize = 20_000;
/// The longest text a Show box holds.
pub const SHOWN: usize = 200_000;
/// What all Show boxes of a run hold together. After that, a text is shown shortened.
const SHOWN_BYTES: usize = 8 * 1024 * 1024;
/// All recorded requests together. After that, texts are cut and the record says so.
const RECORD_BYTES: usize = 12 * 1024 * 1024;
/// And after this, a request keeps only what it was, not its text.
const RECORD_FULL: usize = 16 * 1024 * 1024;
const RECORD_CUT: usize = 2_000;

/// How a box is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Waiting,
    Running,
    /// Waiting for me.
    Asking,
    Done,
    /// Nothing changed, so the last result was used.
    Reused,
    Skipped,
    Failed,
    Stopped,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Asking => "asking",
            Self::Done => "done",
            Self::Reused => "reused",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }
}

/// What I answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub yes: bool,
    pub text: String,
}

#[derive(Default)]
struct Inner {
    seq: u64,
    boxes: HashMap<String, Map<String, Value>>,
    log: Vec<Value>,
    log_dropped: usize,
    requests: Vec<Value>,
    record_bytes: usize,
    shown_bytes: usize,
    paused: bool,
    /// The question that waits, and its answer once given.
    ask: Option<Value>,
    answer: Option<Answer>,
    /// Text not sent yet, and when the last bundle went.
    stream: Option<(String, String)>,
    sent: Option<Instant>,
    finished: Option<String>,
    outcome: Option<&'static str>,
    error: Option<String>,
}

impl Inner {
    /// Forgets what a box shows.
    fn unshow(&mut self, id: &str) {
        let old = self.boxes.get_mut(id).and_then(|b| b.remove("shown"));
        if let Some(Value::String(old)) = old {
            self.shown_bytes -= old.len();
        }
    }

    /// Makes a part of the record fit in the room that is left, and counts it.
    fn fit(&mut self, part: &mut Value) {
        if self.record_bytes + size(part) > RECORD_BYTES {
            cut_texts(part, RECORD_CUT);
            part["cut"] = json!(true);
        }
        if self.record_bytes + size(part) > RECORD_FULL {
            if let Value::Object(map) = part {
                map.retain(|_, v| !v.is_array() && !v.is_object());
            }
            cut_texts(part, 200);
        }
        self.record_bytes += size(part);
    }
}

pub struct Live {
    pub run: String,
    pub workflow: String,
    pub name: String,
    pub started: String,
    began: Instant,
    pub cancel: CancelToken,
    pub spent: Spent,
    inner: Mutex<Inner>,
    answered: Condvar,
    emit: Emit,
}

impl Live {
    pub fn new(workflow: &str, name: &str, waiting: &[String], emit: Emit) -> Self {
        let boxes = waiting
            .iter()
            .map(|id| {
                let mut b = Map::new();
                b.insert("state".to_owned(), json!(State::Waiting.name()));
                (id.clone(), b)
            })
            .collect();
        Self {
            run: new_chat_id(),
            workflow: workflow.to_owned(),
            name: name.to_owned(),
            started: now_iso(),
            began: Instant::now(),
            cancel: CancelToken::new(),
            spent: Spent::default(),
            inner: Mutex::new(Inner {
                boxes,
                ..Inner::default()
            }),
            answered: Condvar::new(),
            emit,
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends one event, numbered, while the state is held: events never overtake each other.
    fn tell(&self, inner: &mut Inner, mut event: Value) {
        inner.seq += 1;
        event["seq"] = json!(inner.seq);
        event["run"] = json!(self.run);
        event["workflow"] = json!(self.workflow);
        (self.emit)(event);
    }

    pub fn begin(&self) {
        let mut inner = self.inner();
        self.tell(&mut inner, json!({ "type": "start", "name": self.name }));
    }

    /// A box starts (again, in a loop): nothing of the last time stays but its requests.
    pub fn start(&self, id: &str) {
        let mut inner = self.inner();
        self.flush(&mut inner);
        inner.unshow(id);
        let b = inner.boxes.entry(id.to_owned()).or_default();
        b.retain(|key, _| key == "requests");
        b.insert("state".to_owned(), json!(State::Running.name()));
        self.tell(
            &mut inner,
            json!({ "type": "box", "box": id, "state": State::Running.name(), "fresh": true }),
        );
    }

    /// Changes what is known about a box. `null` takes a field away.
    pub fn set(&self, id: &str, state: State, mut more: Value) {
        let mut inner = self.inner();
        self.flush(&mut inner);
        if let Some(bytes) = more["shown"].as_str().map(str::len) {
            inner.unshow(id);
            if inner.shown_bytes + bytes > SHOWN_BYTES {
                cut_texts(&mut more, RECORD_CUT);
                more["cut"] = json!(true);
            }
            inner.shown_bytes += more["shown"].as_str().map_or(0, str::len);
        }
        let b = inner.boxes.entry(id.to_owned()).or_default();
        b.insert("state".to_owned(), json!(state.name()));
        let mut event = json!({ "type": "box", "box": id, "state": state.name() });
        for (key, value) in more.as_object().into_iter().flatten() {
            if value.is_null() {
                b.remove(key);
            } else {
                b.insert(key.clone(), value.clone());
            }
            event[key] = value.clone();
        }
        self.tell(&mut inner, event);
    }

    /// The outputs of a box, as the page shows them on its wires.
    pub fn outputs(outputs: &HashMap<String, Arc<Val>>) -> Value {
        Value::Object(
            outputs
                .iter()
                .map(|(id, v)| (id.clone(), v.preview()))
                .collect(),
        )
    }

    /// Streamed text.
    pub fn text(&self, id: &str, more: &str) {
        let mut inner = self.inner();
        let b = inner.boxes.entry(id.to_owned()).or_default();
        let kept = b.entry("text").or_insert_with(|| json!(""));
        if let Value::String(kept) = kept {
            kept.push_str(more);
            if kept.len() > STREAM_KEPT * 2 {
                let from = kept.len() - STREAM_KEPT;
                let from = (from..kept.len())
                    .find(|i| kept.is_char_boundary(*i))
                    .unwrap_or(0);
                kept.drain(..from);
            }
        }
        match &mut inner.stream {
            Some((of, waiting)) if of == id => waiting.push_str(more),
            _ => {
                self.flush(&mut inner);
                inner.stream = Some((id.to_owned(), more.to_owned()));
            }
        }
        if inner.sent.is_none_or(|at| at.elapsed() >= BUNDLE) {
            self.flush(&mut inner);
        }
    }

    fn flush(&self, inner: &mut Inner) {
        if let Some((id, text)) = inner.stream.take() {
            inner.sent = Some(Instant::now());
            self.tell(inner, json!({ "type": "text", "box": id, "text": text }));
        }
    }

    pub fn log(&self, node: Option<&str>, level: &str, text: &str) {
        let mut inner = self.inner();
        self.flush(&mut inner);
        let line = json!({
            "at": now_iso(), "ms": self.ms(), "box": node, "level": level,
            "text": text.chars().take(2_000).collect::<String>(),
        });
        if inner.log.len() >= LOG_LINES {
            inner.log.remove(0);
            inner.log_dropped += 1;
        }
        inner.log.push(line.clone());
        self.tell(&mut inner, json!({ "type": "log", "line": line }));
    }

    pub fn paused(&self, paused: bool) {
        let mut inner = self.inner();
        inner.paused = paused;
        self.tell(&mut inner, json!({ "type": "paused", "paused": paused }));
    }

    fn ms(&self) -> u64 {
        u64::try_from(self.began.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    // ---- asking me ---------------------------------------------------------------------

    /// Shows a question and waits. `None` when the run was stopped first.
    pub fn ask(&self, id: &str, mut question: Value) -> Option<Answer> {
        question["id"] = json!(new_chat_id());
        question["box"] = json!(id);
        self.set(id, State::Asking, json!({}));
        let mut inner = self.inner();
        inner.answer = None;
        inner.ask = Some(question.clone());
        self.tell(&mut inner, json!({ "type": "ask", "ask": question }));
        let answer = loop {
            if self.cancel.is_cancelled() {
                break None;
            }
            if let Some(answer) = inner.answer.take() {
                break Some(answer);
            }
            inner = self
                .answered
                .wait_timeout(inner, Duration::from_millis(100))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        };
        inner.ask = None;
        self.tell(&mut inner, json!({ "type": "ask", "ask": null }));
        answer
    }

    /// The page's answer. `false` when that question does not wait any more.
    pub fn answer(&self, ask: &str, answer: Answer) -> bool {
        let mut inner = self.inner();
        let waits = inner.ask.as_ref().is_some_and(|a| a["id"] == ask) && inner.answer.is_none();
        if waits {
            inner.answer = Some(answer);
            self.answered.notify_all();
        }
        waits
    }

    // ---- what was sent -----------------------------------------------------------------

    /// Records a request as it is about to go. Returns its number, for [`Self::sent`].
    pub fn record(&self, id: &str, mut request: Value) -> usize {
        let mut inner = self.inner();
        request["box"] = json!(id);
        request["at"] = json!(now_iso());
        inner.fit(&mut request);
        inner.requests.push(request);
        let n = inner.requests.len() - 1;
        let count = inner.requests.iter().filter(|r| r["box"] == *id).count();
        let b = inner.boxes.entry(id.to_owned()).or_default();
        b.insert("requests".to_owned(), json!(count));
        self.tell(
            &mut inner,
            json!({ "type": "request", "box": id, "requests": count }),
        );
        n
    }

    /// How a recorded request ended.
    pub fn sent(&self, n: usize, mut result: Value) {
        let mut inner = self.inner();
        inner.fit(&mut result);
        if let Some(request) = inner.requests.get_mut(n) {
            for (key, value) in result.as_object().into_iter().flatten() {
                request[key] = value.clone();
            }
        }
    }

    // ---- the end, and the whole state --------------------------------------------------

    pub fn finish(&self, outcome: &'static str, error: Option<&str>) {
        let mut inner = self.inner();
        self.flush(&mut inner);
        for b in inner.boxes.values_mut() {
            if matches!(b["state"].as_str(), Some("running" | "asking")) {
                b.insert("state".to_owned(), json!(State::Stopped.name()));
            }
        }
        inner.paused = false;
        inner.finished = Some(now_iso());
        inner.outcome = Some(outcome);
        inner.error = error.map(str::to_owned);
        self.tell(
            &mut inner,
            json!({ "type": "done", "outcome": outcome, "error": error, "ms": self.ms() }),
        );
    }

    fn state(&self, inner: &Inner) -> Value {
        json!({
            "run": self.run, "workflow": self.workflow, "name": self.name,
            "startedAt": self.started, "finishedAt": inner.finished,
            "outcome": inner.outcome, "error": inner.error,
            "boxes": inner.boxes, "log": inner.log, "logDropped": inner.log_dropped,
        })
    }

    /// The run as the page shows it, without the recorded requests.
    pub fn snapshot(&self) -> Value {
        let inner = self.inner();
        let mut out = self.state(&inner);
        out["seq"] = json!(inner.seq);
        out["paused"] = json!(inner.paused);
        out["ask"] = json!(inner.ask);
        out
    }

    /// The run as it is kept on disk.
    pub fn to_record(&self) -> Value {
        let inner = self.inner();
        let mut out = self.state(&inner);
        out["requests"] = json!(inner.requests);
        out
    }
}

/// Shortens every text of more than `most` characters.
pub(super) fn cut_texts(v: &mut Value, most: usize) {
    match v {
        Value::String(s) if s.chars().count() > most => {
            let mut short: String = s.chars().take(most).collect();
            short.push('…');
            *s = short;
        }
        Value::Array(list) => list.iter_mut().for_each(|v| cut_texts(v, most)),
        Value::Object(map) => map.values_mut().for_each(|v| cut_texts(v, most)),
        _ => {}
    }
}
