//! Grants for future subagents (review 03 R5). A subagent will never exceed its parent: the only
//! ways to get a [`Grant`] are [`Grant::root`] (from a profile and the workspace) and
//! [`Grant::narrow`] (from a parent), and narrowing takes, field by field, the stricter of the
//! parent and the request:
//!
//! - each capability's decision is the stricter of the two (deny > ask > allow; a capability
//!   the request leaves out is denied), so a parent's deny always wins and a parent's ask stays
//!   ask;
//! - scopes are those requested that lie inside one of the parent's (canonical containment);
//! - the expiry is the earlier one;
//! - the call budget is at most what the parent has left, and every call a child makes is also
//!   drawn from each ancestor's budget (shared, never added).
//!
//! Subagents don't exist yet: this is the type and its tests only. Nothing in the app makes a
//! grant today.
#![allow(dead_code)]

use super::model::{ALL_CAPABILITIES, Capability, Decision, ProfileId, Scope};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// What a parent asks to hand to a child. Fields left `None` ask for nothing more than "the
/// same as the parent" (then the parent's value is used, which is never wider).
#[derive(Clone, Debug, Default)]
pub struct GrantRequest {
    pub decisions: BTreeMap<Capability, Decision>,
    pub scopes: Vec<Scope>,
    pub expires_at: Option<Instant>,
    pub max_calls: Option<u32>,
    pub label: String,
}

/// An authority: per-capability decisions within scopes, until a time, for a number of calls.
#[derive(Debug)]
pub struct Grant {
    decisions: BTreeMap<Capability, Decision>,
    scopes: Vec<Scope>,
    expires_at: Option<Instant>,
    max_calls: u32,
    /// This grant's budget first, then each ancestor's (root last).
    budgets: Vec<Arc<Mutex<u32>>>,
    /// "subagent 'tests' of this reply": the names from the root down, for the approval card.
    chain: Vec<String>,
}

impl Grant {
    /// The top grant for a reply: the profile's capabilities (allow, or ask when
    /// `ask_first`), everything else denied, within the workspace folders.
    pub fn root(
        profile: ProfileId,
        workspace: &[String],
        ask_first: bool,
        expires_at: Option<Instant>,
        max_calls: u32,
    ) -> Self {
        let decisions = ALL_CAPABILITIES
            .into_iter()
            .map(|c| {
                // Execute needs a command-specific decision. These future grants do not carry
                // a resolved program or an argument prefix, so they confer no Execute authority.
                let d = if c != Capability::Execute
                    && profile.grants_capability(c)
                    && c.available().is_ok()
                {
                    // H2: a change is never allowed by a grant alone (the edit approval and the
                    // change's own checks decide it), so Write is at most ask.
                    if ask_first || c == Capability::Write {
                        Decision::Ask
                    } else {
                        Decision::Allow
                    }
                } else {
                    Decision::Deny
                };
                (c, d)
            })
            .collect();
        Self {
            decisions,
            scopes: workspace
                .iter()
                .map(|f| Scope::folder(f.as_str()))
                .collect(),
            expires_at,
            max_calls,
            budgets: vec![Arc::new(Mutex::new(max_calls))],
            chain: vec!["this reply".to_owned()],
        }
    }

    /// The decision for one capability (missing = deny).
    pub fn decision(&self, c: Capability) -> Decision {
        self.decisions.get(&c).copied().unwrap_or(Decision::Deny)
    }

    pub fn scopes(&self) -> &[Scope] {
        &self.scopes
    }

    pub fn expires_at(&self) -> Option<Instant> {
        self.expires_at
    }

    pub fn max_calls(&self) -> u32 {
        self.max_calls
    }

    pub fn chain(&self) -> &[String] {
        &self.chain
    }

    /// Calls left: the smallest of this grant's and every ancestor's remaining budget.
    pub fn calls_left(&self) -> u32 {
        self.budgets
            .iter()
            .map(|b| *b.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
            .min()
            .unwrap_or(0)
    }

    /// The decision for a call needing `c` in `scope` at `now`: deny when out of scope,
    /// expired or out of budget, else this grant's decision for `c`.
    pub fn allows(&self, c: Capability, scope: &Scope, now: Instant) -> Decision {
        if self.expires_at.is_some_and(|t| now >= t)
            || self.calls_left() == 0
            || !self.scopes.iter().any(|s| s.covers(scope))
        {
            return Decision::Deny;
        }
        self.decision(c)
    }

    /// Takes one call from this grant and every ancestor; false (and nothing taken) when any
    /// of them has none left.
    pub fn use_call(&self) -> bool {
        // Locked root first, then down, always in the same order.
        let mut guards: Vec<_> = self
            .budgets
            .iter()
            .rev()
            .map(|b| b.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
            .collect();
        if guards.iter().any(|g| **g == 0) {
            return false;
        }
        for g in &mut guards {
            **g -= 1;
        }
        true
    }

    /// A child grant: never wider than `self` in any field (see the module docs).
    pub fn narrow(&self, req: &GrantRequest) -> Grant {
        let decisions = ALL_CAPABILITIES
            .into_iter()
            .map(|c| {
                let asked = req.decisions.get(&c).copied().unwrap_or(Decision::Deny);
                (c, asked.max(self.decision(c)))
            })
            .collect();
        let scopes = req
            .scopes
            .iter()
            .filter(|s| self.scopes.iter().any(|p| p.covers(s)))
            .cloned()
            .collect();
        let expires_at = match (self.expires_at, req.expires_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let left = self.calls_left();
        let max_calls = req.max_calls.map_or(left, |m| m.min(left));
        let mut budgets = vec![Arc::new(Mutex::new(max_calls))];
        budgets.extend(self.budgets.iter().cloned());
        let mut chain = self.chain.clone();
        chain.push(if req.label.trim().is_empty() {
            "subagent".to_owned()
        } else {
            format!("subagent ‘{}’", req.label.trim())
        });
        Grant {
            decisions,
            scopes,
            expires_at,
            max_calls,
            budgets,
            chain,
        }
    }

    /// Whether `self` is no wider than `parent` in every field (what the tests check).
    pub fn is_within(&self, parent: &Grant) -> bool {
        ALL_CAPABILITIES
            .into_iter()
            .all(|c| self.decision(c) >= parent.decision(c))
            && self
                .scopes
                .iter()
                .all(|s| parent.scopes.iter().any(|p| p.covers(s)))
            && match (self.expires_at, parent.expires_at) {
                (_, None) => true,
                (Some(c), Some(p)) => c <= p,
                (None, Some(_)) => false,
            }
            && self.max_calls <= parent.max_calls
    }
}
