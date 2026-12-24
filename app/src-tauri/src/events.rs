//! The in-session event log (review 04, observability roadmap item 1; stage S5).
//!
//! A ring buffer of structured events kept in memory for this run only: model loads and
//! unloads, retries, failed replies, context overflows, possible truncation, compactions and
//! cancellations. The Monitor's "Recent events" card shows it (`diag_events`).
//!
//! **No content.** An event's text is built from fixed wording, model names, counts, timings
//! and error *kinds*. Never message text, file contents, paths, or an error's own message
//! (which can quote the prompt). Tests check the wording.
//!
//! Adding a kind: add a variant to [`EventKind`] (its snake_case name is what the page filters
//! on) and call [`EventLog::record`]. S2b will add permission decisions this way.

use observatory_chats::now_iso;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};

/// How many events are kept; older ones are dropped (and counted).
pub const CAPACITY: usize = 500;
/// The longest text kept for one event.
const MAX_TEXT: usize = 300;

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// A reply had to load the model first (Ollama's `load_duration` was long).
    ModelLoad,
    /// The owner unloaded a model from memory.
    ModelUnload,
    /// A temporary failure before the stream started; the request was sent again.
    Retry,
    /// A reply or a summary failed.
    Error,
    /// A request did not fit the model's context and Ollama refused it.
    ContextOverflow,
    /// Ollama evaluated far fewer tokens than estimated: part of the prompt may be missing.
    PossibleTruncation,
    /// A summary was written, saved or removed.
    Compaction,
    /// A reply or a summary was stopped.
    Cancellation,
    /// S2b: the permission engine decided a tool call (decision, tool, profile, the rule's
    /// name; never the call's arguments, paths or results).
    PermissionDecision,
    /// D20: a plug-in started, stopped, failed or was switched off (its name, never a path).
    McpServer,
    /// D20: a plug-in's tool was called or refused (names, the decision and how it ended;
    /// never its arguments or result).
    McpCall,
}

/// One entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Event {
    /// Increases by one per event this run; the page asks for events after the last it saw.
    pub seq: u64,
    /// ISO time (UTC), as the rest of the app writes it.
    pub at: String,
    pub kind: EventKind,
    /// Plain words, no content (see the module docs).
    pub text: String,
}

#[derive(Default)]
struct Ring {
    events: VecDeque<Event>,
    next: u64,
    dropped: u64,
}

/// The ring buffer. Cheap to share (`Arc`); a poisoned lock is carried on through.
pub struct EventLog {
    ring: Mutex<Ring>,
    capacity: usize,
}

impl Default for EventLog {
    fn default() -> Self {
        Self::new(CAPACITY)
    }
}

impl EventLog {
    pub fn new(capacity: usize) -> Self {
        Self {
            ring: Mutex::default(),
            capacity: capacity.max(1),
        }
    }

    fn ring(&self) -> std::sync::MutexGuard<'_, Ring> {
        self.ring
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Adds an event (text cut to a few hundred characters). Returns its `seq`.
    pub fn record(&self, kind: EventKind, text: impl Into<String>) -> u64 {
        let mut text: String = text.into();
        if text.chars().count() > MAX_TEXT {
            text = text.chars().take(MAX_TEXT - 1).collect::<String>() + "…";
        }
        let mut ring = self.ring();
        ring.next += 1;
        let seq = ring.next;
        ring.events.push_back(Event {
            seq,
            at: now_iso(),
            kind,
            text,
        });
        while ring.events.len() > self.capacity {
            ring.events.pop_front();
            ring.dropped += 1;
        }
        seq
    }

    /// Events after `since` (all when `None`), oldest first, and how many were dropped.
    pub fn list(&self, since: Option<u64>) -> (Vec<Event>, u64) {
        let ring = self.ring();
        let events = ring
            .events
            .iter()
            .filter(|e| since.is_none_or(|s| e.seq > s))
            .cloned()
            .collect();
        (events, ring.dropped)
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }
}

/// The app's one log, shared by every service and the `diag_events` command.
pub fn global() -> Arc<EventLog> {
    static LOG: OnceLock<Arc<EventLog>> = OnceLock::new();
    Arc::clone(LOG.get_or_init(|| Arc::new(EventLog::default())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_keeps_the_newest_and_counts_what_it_drops() {
        let log = EventLog::new(3);
        for i in 0..5 {
            log.record(EventKind::Retry, format!("retry {i}"));
        }
        let (events, dropped) = log.list(None);
        assert_eq!(dropped, 2);
        assert_eq!(events.iter().map(|e| e.seq).collect::<Vec<_>>(), [3, 4, 5]);
        let (later, _) = log.list(Some(4));
        assert_eq!(later.len(), 1);
        assert_eq!(later[0].text, "retry 4");
    }

    #[test]
    fn events_serialise_with_snake_case_kinds_and_short_text() {
        let log = EventLog::new(10);
        log.record(EventKind::ContextOverflow, "x".repeat(1000));
        let (events, _) = log.list(None);
        let v = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(v["kind"], "context_overflow");
        assert_eq!(v["text"].as_str().unwrap().chars().count(), MAX_TEXT);
        assert!(v["at"].as_str().unwrap().ends_with('Z'));
    }
}
