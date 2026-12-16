//! Review M1 (2026-12-17): what a whole reply cost, over every request it made.
//!
//! A reply with tools sends several requests (rounds). The message's `stats` keep LOCAL's shape:
//! the last successful request, which the reply's speed line shows. The `usage` key added here
//! is the sum over all rounds, so Settings › Usage can count tool loops in full. Old chats have
//! no `usage`; Usage then falls back to `stats` and says those totals may be low.
//!
//! ```json
//! "usage": { "requests": 3, "measured": 3, "promptTokens": 4500, "outputTokens": 120,
//!            "evalMs": 900, "promptEvalMs": 400, "loadMs": 0, "totalMs": 1500 }
//! ```
//! `requests` counts every round whose request reached Ollama (the transport sent its body; also
//! a stopped or failed one). A round refused before sending, or one that could not connect,
//! is not counted. `measured` is how many of them carried Ollama's counts.

use observatory_chats::JsonObject;
use observatory_ollama::{TurnOutcome, TurnStats};

/// The key on a saved reply.
pub const USAGE_KEY: &str = "usage";

/// Running totals over a reply's requests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoundUsage {
    pub requests: u64,
    pub measured: u64,
    pub prompt_tokens: u64,
    pub output_tokens: u64,
    pub eval_ms: u64,
    pub prompt_eval_ms: u64,
    pub load_ms: u64,
    pub total_ms: u64,
}

impl RoundUsage {
    /// Adds one round's counts, when its request was sent (a retry within the round is still
    /// one request: Ollama answers only the last).
    pub fn add_round(&mut self, outcome: &TurnOutcome) {
        if !outcome.sent_attempts.is_empty() {
            self.add(&outcome.stats);
        }
    }

    /// Adds one sent request's counts.
    fn add(&mut self, stats: &TurnStats) {
        self.requests += 1;
        if stats.prompt_tokens.is_some() || stats.output_tokens.is_some() {
            self.measured += 1;
        }
        let n = |v: Option<u64>| v.unwrap_or(0);
        self.prompt_tokens = self.prompt_tokens.saturating_add(n(stats.prompt_tokens));
        self.output_tokens = self.output_tokens.saturating_add(n(stats.output_tokens));
        self.eval_ms = self.eval_ms.saturating_add(n(stats.eval_ms));
        self.prompt_eval_ms = self.prompt_eval_ms.saturating_add(n(stats.prompt_eval_ms));
        self.load_ms = self.load_ms.saturating_add(n(stats.load_ms));
        self.total_ms = self.total_ms.saturating_add(n(stats.total_ms));
    }

    /// The saved object, or `None` when no request was answered.
    pub fn to_object(&self) -> Option<JsonObject> {
        if self.requests == 0 {
            return None;
        }
        let mut o = JsonObject::new();
        o.insert("requests", self.requests);
        o.insert("measured", self.measured);
        o.insert("promptTokens", self.prompt_tokens);
        o.insert("outputTokens", self.output_tokens);
        o.insert("evalMs", self.eval_ms);
        o.insert("promptEvalMs", self.prompt_eval_ms);
        o.insert("loadMs", self.load_ms);
        o.insert("totalMs", self.total_ms);
        Some(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(prompt: u64, output: u64) -> TurnStats {
        TurnStats {
            prompt_tokens: Some(prompt),
            output_tokens: Some(output),
            eval_ms: Some(10),
            total_ms: Some(20),
            ..TurnStats::default()
        }
    }

    #[test]
    fn three_rounds_add_up_and_an_unmeasured_one_still_counts_as_a_request() {
        let mut u = RoundUsage::default();
        assert_eq!(u.to_object(), None);
        u.add(&stats(1000, 10));
        u.add(&stats(1500, 20));
        u.add(&stats(2000, 30));
        u.add(&TurnStats::default());
        let o = u.to_object().unwrap();
        assert_eq!(o.get("requests").and_then(|v| v.as_f64()), Some(4.0));
        assert_eq!(o.get("measured").and_then(|v| v.as_f64()), Some(3.0));
        assert_eq!(o.get("promptTokens").and_then(|v| v.as_f64()), Some(4500.0));
        assert_eq!(o.get("outputTokens").and_then(|v| v.as_f64()), Some(60.0));
        assert_eq!(o.get("totalMs").and_then(|v| v.as_f64()), Some(60.0));
    }

    fn outcome(sent: &[u32], stats: TurnStats) -> TurnOutcome {
        TurnOutcome {
            sent_attempts: sent.to_vec(),
            attempted: !sent.is_empty(),
            reason: observatory_ollama::FinishReason::Failed,
            stats,
            error: None,
            retries: Vec::new(),
        }
    }

    #[test]
    fn a_round_that_never_reached_ollama_is_not_a_request() {
        let mut u = RoundUsage::default();
        // Refused before sending, or no connection: nothing went out.
        u.add_round(&outcome(&[], TurnStats::default()));
        assert_eq!(u.to_object(), None);
        let mut refused = outcome(&[], TurnStats::default());
        refused.attempted = true; // tried to connect, nothing sent
        u.add_round(&refused);
        assert_eq!(u.to_object(), None);
        // Sent (after one retry) and answered: one request.
        u.add_round(&outcome(&[2], stats(100, 5)));
        let o = u.to_object().unwrap();
        assert_eq!(o.get("requests").and_then(|v| v.as_f64()), Some(1.0));
        assert_eq!(o.get("promptTokens").and_then(|v| v.as_f64()), Some(100.0));
    }
}
