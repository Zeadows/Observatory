//! Review M1 (2026-12-17): what a whole reply cost, over every request it made.
//!
//! A reply with tools sends several requests (rounds). The message's `stats` keep LOCAL's shape:
//! the last successful request, which the reply's speed line shows. The `usage` key added here
//! is the sum over all rounds, so Settings › Usage can count tool loops in full. Old chats have
//! no `usage`; Usage then falls back to `stats` and says those totals may be low.
//!
//! ```json
//! "usage": { "requests": 3, "streamed": 3, "measured": 3, "inputMeasured": 3,
//!            "outputMeasured": 3, "timeMeasured": 3, "promptTokens": 4500,
//!            "outputTokens": 120, "evalMs": 900, "promptEvalMs": 400, "loadMs": 0,
//!            "totalMs": 1500, "elapsedMs": 2100 }
//! ```
//! `requests` counts every request Ollama answered ([`Delivery::Answered`]), so a "busy" answer
//! that was retried within a round counts as one more. A round refused before sending, or one
//! Ollama never answered, is not counted. `streamed` is how many rounds Ollama started to
//! answer with a reply: only those carry counts. Of them, `inputMeasured`, `outputMeasured` and
//! `timeMeasured` carried Ollama's prompt count, output count and time; a stopped stream often
//! carries none, and Usage then says the totals are incomplete instead of counting it as zero.
//! `measured` (either count) is kept for older readers. `totalMs` is Ollama's own time;
//! `elapsedMs` is the whole reply from Send to the end, tools included.
//!
//! Final review F9: speed is only ever output over the writing time of the SAME request.
//! `evalMeasured` counts requests that sent a writing time (separate from `timeMeasured`, which
//! is Ollama's total). `decodeTokens` / `decodeMs` add up only requests that sent both an output
//! count and a writing time; `decodeUnpaired` counts requests that wrote tokens without a
//! writing time, which the speed leaves out (and Usage says so).
//!
//! [`Delivery::Answered`]: observatory_ollama::Delivery::Answered

use observatory_chats::JsonObject;
use observatory_ollama::{TurnOutcome, TurnStats};

/// The key on a saved reply.
pub const USAGE_KEY: &str = "usage";

/// Running totals over a reply's requests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoundUsage {
    pub requests: u64,
    pub streamed: u64,
    pub measured: u64,
    pub input_measured: u64,
    pub output_measured: u64,
    pub time_measured: u64,
    /// F9: requests that sent a writing time (`eval_duration`).
    pub eval_measured: u64,
    /// F9: output tokens and writing time of the requests that sent both (the speed's samples).
    pub decode_tokens: u64,
    pub decode_ms: u64,
    /// F9: requests that wrote tokens but sent no writing time: left out of the speed.
    pub decode_unpaired: u64,
    pub prompt_tokens: u64,
    pub output_tokens: u64,
    pub eval_ms: u64,
    pub prompt_eval_ms: u64,
    pub load_ms: u64,
    pub total_ms: u64,
    /// The whole reply, Send to end (set once, when the reply is saved).
    pub elapsed_ms: Option<u64>,
}

impl RoundUsage {
    /// Adds one round: each attempt Ollama answered is a request it received, and the round's
    /// counts belong to the one it streamed.
    pub fn add_round(&mut self, outcome: &TurnOutcome) {
        self.requests += outcome.answered_attempts.len() as u64;
        if outcome.streamed {
            self.add_streamed(&outcome.stats);
        }
    }

    /// Adds the counts of one streamed request (one that may be missing some of them).
    fn add_streamed(&mut self, stats: &TurnStats) {
        self.streamed += 1;
        if stats.prompt_tokens.is_some() || stats.output_tokens.is_some() {
            self.measured += 1;
        }
        self.input_measured += u64::from(stats.prompt_tokens.is_some());
        self.output_measured += u64::from(stats.output_tokens.is_some());
        self.time_measured += u64::from(stats.total_ms.is_some());
        self.eval_measured += u64::from(stats.eval_ms.is_some());
        match (stats.output_tokens, stats.eval_ms) {
            (Some(tokens), Some(ms)) if tokens > 0 && ms > 0 => {
                self.decode_tokens = self.decode_tokens.saturating_add(tokens);
                self.decode_ms = self.decode_ms.saturating_add(ms);
            }
            (Some(tokens), _) if tokens > 0 => self.decode_unpaired += 1,
            _ => {}
        }
        let n = |v: Option<u64>| v.unwrap_or(0);
        self.prompt_tokens = self.prompt_tokens.saturating_add(n(stats.prompt_tokens));
        self.output_tokens = self.output_tokens.saturating_add(n(stats.output_tokens));
        self.eval_ms = self.eval_ms.saturating_add(n(stats.eval_ms));
        self.prompt_eval_ms = self.prompt_eval_ms.saturating_add(n(stats.prompt_eval_ms));
        self.load_ms = self.load_ms.saturating_add(n(stats.load_ms));
        self.total_ms = self.total_ms.saturating_add(n(stats.total_ms));
    }

    /// The saved object, or `None` when Ollama answered no request.
    pub fn to_object(&self) -> Option<JsonObject> {
        if self.requests == 0 {
            return None;
        }
        let mut o = JsonObject::new();
        o.insert("requests", self.requests);
        o.insert("streamed", self.streamed);
        o.insert("measured", self.measured);
        o.insert("inputMeasured", self.input_measured);
        o.insert("outputMeasured", self.output_measured);
        o.insert("timeMeasured", self.time_measured);
        o.insert("evalMeasured", self.eval_measured);
        o.insert("decodeTokens", self.decode_tokens);
        o.insert("decodeMs", self.decode_ms);
        o.insert("decodeUnpaired", self.decode_unpaired);
        o.insert("promptTokens", self.prompt_tokens);
        o.insert("outputTokens", self.output_tokens);
        o.insert("evalMs", self.eval_ms);
        o.insert("promptEvalMs", self.prompt_eval_ms);
        o.insert("loadMs", self.load_ms);
        o.insert("totalMs", self.total_ms);
        if let Some(ms) = self.elapsed_ms {
            o.insert("elapsedMs", ms);
        }
        Some(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use observatory_ollama::Delivery;

    fn stats(prompt: u64, output: u64) -> TurnStats {
        TurnStats {
            prompt_tokens: Some(prompt),
            output_tokens: Some(output),
            eval_ms: Some(10),
            total_ms: Some(20),
            ..TurnStats::default()
        }
    }

    fn get(o: &JsonObject, k: &str) -> Option<f64> {
        o.get(k).and_then(|v| v.as_f64())
    }

    fn outcome(answered: &[u32], streamed: bool, stats: TurnStats) -> TurnOutcome {
        TurnOutcome {
            sent_attempts: answered.to_vec(),
            attempted: !answered.is_empty(),
            answered_attempts: answered.to_vec(),
            streamed,
            reason: observatory_ollama::FinishReason::Failed,
            stats,
            error: None,
            retries: Vec::new(),
        }
    }

    #[test]
    fn three_rounds_add_up_and_an_unmeasured_one_is_counted_as_not_measured() {
        let mut u = RoundUsage::default();
        assert_eq!(u.to_object(), None);
        u.add_round(&outcome(&[1], true, stats(1000, 10)));
        u.add_round(&outcome(&[1], true, stats(1500, 20)));
        u.add_round(&outcome(&[1], true, stats(2000, 30)));
        // A stopped stream: Ollama answered, but sent no counts.
        u.add_round(&outcome(&[1], true, TurnStats::default()));
        u.elapsed_ms = Some(5000);
        let o = u.to_object().unwrap();
        assert_eq!(get(&o, "requests"), Some(4.0));
        assert_eq!(get(&o, "streamed"), Some(4.0));
        assert_eq!(get(&o, "measured"), Some(3.0));
        assert_eq!(get(&o, "inputMeasured"), Some(3.0));
        assert_eq!(get(&o, "outputMeasured"), Some(3.0));
        assert_eq!(get(&o, "timeMeasured"), Some(3.0));
        assert_eq!(get(&o, "promptTokens"), Some(4500.0));
        assert_eq!(get(&o, "outputTokens"), Some(60.0));
        assert_eq!(get(&o, "totalMs"), Some(60.0));
        assert_eq!(get(&o, "elapsedMs"), Some(5000.0));
    }

    #[test]
    fn input_output_and_time_are_measured_separately() {
        let mut u = RoundUsage::default();
        u.add_round(&outcome(
            &[1],
            true,
            TurnStats {
                output_tokens: Some(7),
                ..TurnStats::default()
            },
        ));
        let o = u.to_object().unwrap();
        assert_eq!(get(&o, "measured"), Some(1.0));
        assert_eq!(get(&o, "inputMeasured"), Some(0.0));
        assert_eq!(get(&o, "outputMeasured"), Some(1.0));
        assert_eq!(get(&o, "timeMeasured"), Some(0.0));
    }

    /// Final review F9: two requests write 50 tokens each; only one sent a writing time. The
    /// speed's samples are that request alone, and the other is counted as left out.
    #[test]
    fn speed_samples_pair_output_with_the_same_requests_writing_time() {
        let mut u = RoundUsage::default();
        let timed = TurnStats {
            output_tokens: Some(50),
            eval_ms: Some(1000),
            total_ms: Some(1200),
            ..TurnStats::default()
        };
        let untimed = TurnStats {
            output_tokens: Some(50),
            total_ms: Some(1500),
            ..TurnStats::default()
        };
        u.add_round(&outcome(&[1], true, timed));
        u.add_round(&outcome(&[1], true, untimed));
        let o = u.to_object().unwrap();
        assert_eq!(get(&o, "outputTokens"), Some(100.0));
        assert_eq!(get(&o, "evalMs"), Some(1000.0));
        assert_eq!(get(&o, "timeMeasured"), Some(2.0));
        assert_eq!(get(&o, "evalMeasured"), Some(1.0));
        assert_eq!(get(&o, "decodeTokens"), Some(50.0));
        assert_eq!(get(&o, "decodeMs"), Some(1000.0));
        assert_eq!(get(&o, "decodeUnpaired"), Some(1.0));
    }

    #[test]
    fn only_requests_ollama_answered_are_counted() {
        let mut u = RoundUsage::default();
        // Refused before sending: nothing went out.
        let refused = outcome(&[], false, TurnStats::default());
        assert_eq!(refused.delivery(), Delivery::NotSent);
        u.add_round(&refused);
        assert_eq!(u.to_object(), None);
        // Tried to connect (a remote transport may even have taken the body), never answered.
        let mut failed = outcome(&[], false, TurnStats::default());
        failed.attempted = true;
        failed.sent_attempts = vec![1];
        assert_eq!(failed.delivery(), Delivery::Unconfirmed);
        u.add_round(&failed);
        assert_eq!(u.to_object(), None);
        // "Busy", then answered after a retry: two requests reached Ollama, one streamed.
        u.add_round(&outcome(&[1, 2], true, stats(100, 5)));
        let o = u.to_object().unwrap();
        assert_eq!(get(&o, "requests"), Some(2.0));
        assert_eq!(get(&o, "streamed"), Some(1.0));
        assert_eq!(get(&o, "promptTokens"), Some(100.0));
        // An answer with an error status (no stream) is a request with no counts to miss.
        u.add_round(&outcome(&[1], false, TurnStats::default()));
        let o = u.to_object().unwrap();
        assert_eq!(get(&o, "requests"), Some(3.0));
        assert_eq!(get(&o, "streamed"), Some(1.0));
        assert_eq!(get(&o, "inputMeasured"), Some(1.0));
    }
}
