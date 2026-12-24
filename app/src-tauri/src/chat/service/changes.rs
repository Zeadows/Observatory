//! H2: one call to a write tool inside a running reply: decided by the permission engine,
//! worked out as a diff, asked about when the engine says so (the card shows the diff), then
//! made with a checkpoint (`dev/edits.rs`). Undo of a reply's changes (`chat_undo`) is here too.
//!
//! The order is fixed: the engine decides first (a refusal never reads anything); the change is
//! planned (paths checked, the file read through a checked handle, the diff made, nothing
//! written); a whole-file replacement is decided again as one (always asked); the owner answers
//! when asked; the engine decides once more after the wait (a revocation meanwhile wins); only
//! then is the change made, after its checkpoint is written.

use super::ask::{self, Answer};
use super::turn::{PathCorrection, TurnRun, record_json};
use super::{ChatService, Sink, check_chat_id, message_json, store_error};
use crate::chat::request_record;
use crate::dev::edits::{self, TaskCtx};
use crate::dev::tools::js_slice;
use crate::permissions::engine::Verdict;
use crate::permissions::model::{Capability, Decision};
use observatory_chats::{JsonObject, JsonValue, Message, is_valid_message_id, new_message_id};
use observatory_ollama::CancelToken;
use serde_json::{Value, json};

/// How much of a diff the request record keeps per change (the reply's chip keeps the whole
/// diff, itself capped by `dev/diff.rs`).
const RECORD_DIFF_CHARS: usize = 8000;

/// H9: why a change card answered after another computer's change was refused.
const CHANGED_WHILE_WAITING: &str = "Files may have changed on another computer while this waited, so nothing was changed. Try again for a fresh approval.";

/// What one write call came to.
pub(super) struct ChangeOutcome {
    pub id: String,
    pub verdict: Verdict,
    pub answer: Option<&'static str>,
    /// What the model is told.
    pub output: String,
    /// The chip record (with `change` when a change was worked out).
    pub lookup: JsonObject,
    /// The request record's result line (with `change` too).
    pub result: Value,
    /// Something on disk changed (at least one step was made).
    pub changed: bool,
}

fn path_arg(args: &Value) -> JsonValue {
    ["path", "from"]
        .iter()
        .find_map(|k| args.get(*k).and_then(Value::as_str))
        .map_or(JsonValue::Null, JsonValue::from)
}

/// The change as the request record keeps it: no file content beyond the capped diff.
fn record_change(change: &Value) -> Value {
    let mut c = change.clone();
    if let Some(text) = c.pointer("/diff/text").and_then(Value::as_str)
        && text.chars().count() > RECORD_DIFF_CHARS
    {
        let cut = js_slice(text, RECORD_DIFF_CHARS);
        c["diff"]["text"] = Value::from(format!("{cut}\n… (cut here; the reply keeps more)"));
    }
    c
}

impl ChatService {
    /// The workspace folders now, limited to the ones the engine just checked.
    fn change_folders(&self, run: &TurnRun, scope: &[String]) -> Vec<String> {
        let same = |r: &String, f: &String| {
            if cfg!(windows) {
                r.eq_ignore_ascii_case(f)
            } else {
                r == f
            }
        };
        self.workspace_for(run, Capability::Write)
            .into_iter()
            .filter(|f| scope.iter().any(|r| same(r, f)))
            .collect()
    }

    /// One write call (see the module docs). `verdict` is the engine's decision made by the
    /// caller; `counts` are the changes used and allowed in this reply; `task_folders` the
    /// folders the owner allowed changes in for this reply.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn change_call(
        &self,
        run: &TurnRun,
        name: &str,
        (args, correction): (&Value, Option<&PathCorrection>),
        offered: bool,
        mut verdict: Verdict,
        counts: (usize, usize),
        task_folders: &mut Vec<String>,
        hold: impl FnOnce(&edits::Plan) -> Option<(&'static str, String)>,
        cancel: &CancelToken,
        sink: &mut Sink,
    ) -> Result<ChangeOutcome, (Verdict, String)> {
        let id = new_message_id();
        let stored = edits::stored_args(args);
        let finish = |verdict: Verdict,
                      answer: Option<&'static str>,
                      ok: bool,
                      path: JsonValue,
                      summary: String,
                      output: String,
                      change: Option<Value>,
                      sink: &mut Sink| {
            let changed = change
                .as_ref()
                .and_then(|c| c.get("applied"))
                .and_then(Value::as_bool)
                == Some(true);
            let output = match correction {
                Some(correction) => correction.annotate(name, ok, output),
                None => output,
            };
            let mut lookup = JsonObject::new();
            lookup.insert("id", id.as_str());
            lookup.insert("tool", name);
            lookup.insert("args", JsonValue::from(stored.clone()));
            lookup.insert("ok", ok);
            lookup.insert("path", path);
            lookup.insert("summary", js_slice(&summary, 120));
            lookup.insert("output", output.as_str());
            lookup.insert("status", "done");
            lookup.insert(
                "permission",
                JsonValue::from(crate::permissions::engine::verdict_json(&verdict, &[])),
            );
            let mut result = request_record::result_value(
                name,
                ("lookupId", &id),
                if ok { "done" } else { "refused" },
                &output,
            );
            if let Some(c) = &change {
                lookup.insert("change", JsonValue::from(c.clone()));
                result["change"] = record_change(c);
            }
            sink(json!({ "type": "lookup", "lookup": record_json(&lookup) }));
            Ok(ChangeOutcome {
                id: id.clone(),
                verdict,
                answer,
                output,
                lookup,
                result,
                changed,
            })
        };
        let first_line = |t: &str| t.split('\n').next().unwrap_or_default().to_owned();

        if verdict.decision == Decision::Deny {
            let text = match verdict.rule {
                "limit" => format!(
                    "Change limit reached ({} per reply), so nothing was changed. Finish with what you have.",
                    counts.1
                ),
                "outsideWorkspace" => verdict.reason.clone(),
                _ => format!("Refused: {}, so nothing was changed.", verdict.reason),
            };
            return finish(
                verdict,
                None,
                false,
                path_arg(args),
                first_line(&text),
                text,
                None,
                sink,
            );
        }
        let folders = self.change_folders(run, &verdict.scope);
        let plan = match edits::plan(&folders, name, args) {
            Ok(p) => p,
            Err(e) => {
                return finish(
                    verdict,
                    None,
                    false,
                    path_arg(args),
                    first_line(&e),
                    e,
                    None,
                    sink,
                );
            }
        };
        if let Some((rule, note)) = hold(&plan) {
            verdict.decision = Decision::Deny;
            verdict.rule = rule;
            verdict.reason = note.clone();
            return Err((verdict, note));
        }
        let mut change = plan.to_json();
        if plan.overwrite {
            // Replacing a whole existing file is always confirmed.
            verdict = self.decide(
                run,
                name,
                args,
                offered,
                counts.0,
                counts.1,
                true,
                task_folders,
            );
        }
        if let Some(correction) = correction {
            correction.keep_scope(&mut verdict);
            if verdict.decision == Decision::Deny {
                let text = format!("Refused: {}, so nothing was changed.", verdict.reason);
                return finish(
                    verdict,
                    None,
                    false,
                    JsonValue::from(plan.path.as_str()),
                    first_line(&text),
                    text,
                    Some(change),
                    sink,
                );
            }
        }
        if plan.broad_move()
            && let Ok(settings) = self.settings.get()
        {
            verdict = crate::permissions::engine::planned_change_verdict(
                verdict,
                self.permissions.mode_for(Some(&run.chat_id), &settings),
                true,
            );
        }
        let mut answer: Option<&'static str> = None;
        if verdict.decision == Decision::Ask {
            let scope = ask::AskScope {
                profile: verdict.profile.id().to_owned(),
                capability: "write".to_owned(),
                folders: verdict.scope.clone(),
                rule: verdict.rule.to_owned(),
                remote_origin: run
                    .setup
                    .destination()
                    .remote
                    .then(|| run.setup.destination().origin.clone()),
                outside: run.outside.clone(),
                ..ask::AskScope::default()
            };
            // H9: the remote change count this card was shown under. A change or command from
            // another computer while it waits ends the wait, and an answer that arrives first
            // is refused, as for command and trust cards.
            let generation = self
                .settings
                .get()
                .ok()
                .map(|s| crate::permissions::mode::change_generation(&s));
            let unchanged = || {
                self.settings
                    .get()
                    .ok()
                    .map(|s| crate::permissions::mode::change_generation(&s))
                    == generation
            };
            let still_allowed = || {
                let mut fresh =
                    self.decide(run, name, args, true, 0, usize::MAX, plan.overwrite, &[]);
                if let Some(correction) = correction {
                    correction.keep_scope(&mut fresh);
                }
                unchanged() && fresh.decision != Decision::Deny
            };
            match self.ask_lookup(
                &run.chat_id,
                &id,
                name,
                &stored,
                &scope,
                Some(&change),
                cancel,
                sink,
                &still_allowed,
            ) {
                Ok(_) if !unchanged() => {
                    answer = Some("revoked");
                    let text = CHANGED_WHILE_WAITING.to_owned();
                    change["applied"] = Value::Bool(false);
                    return finish(
                        Verdict {
                            decision: Decision::Deny,
                            reason: text.clone(),
                            ..verdict
                        },
                        answer,
                        false,
                        JsonValue::from(plan.path.as_str()),
                        first_line(&text),
                        text,
                        Some(change),
                        sink,
                    );
                }
                Ok(given) => {
                    answer = Some(given.id());
                    if given == Answer::Task {
                        for f in &verdict.scope {
                            if !task_folders.contains(f) {
                                task_folders.push(f.clone());
                            }
                        }
                    }
                    // Decided again after the wait: a revocation meanwhile still wins.
                    let mut again = self.decide(
                        run,
                        name,
                        args,
                        offered,
                        counts.0,
                        counts.1,
                        plan.overwrite,
                        task_folders,
                    );
                    if let Some(correction) = correction {
                        correction.keep_scope(&mut again);
                    }
                    if again.decision == Decision::Deny {
                        let text = format!("Refused: {}, so nothing was changed.", again.reason);
                        change["applied"] = Value::Bool(false);
                        return finish(
                            again,
                            answer,
                            false,
                            JsonValue::from(plan.path.as_str()),
                            first_line(&text),
                            text,
                            Some(change),
                            sink,
                        );
                    }
                    verdict = Verdict {
                        decision: Decision::Allow,
                        reason: format!("you chose Allow ({})", given.id()),
                        ..verdict
                    };
                }
                Err(refusal) => {
                    answer = Some(if refusal.output == ask::STOPPED {
                        "stopped"
                    } else if refusal.output == ask::TIMED_OUT {
                        "timeout"
                    } else if refusal.output == ask::REVOKED {
                        "revoked"
                    } else {
                        "deny"
                    });
                    let text = ask::change_refusal(refusal.output).to_owned();
                    change["applied"] = Value::Bool(false);
                    return finish(
                        Verdict {
                            decision: Decision::Deny,
                            reason: refusal.summary.to_owned(),
                            ..verdict
                        },
                        answer,
                        false,
                        JsonValue::from(plan.path.as_str()),
                        refusal.summary.to_owned(),
                        text,
                        Some(change),
                        sink,
                    );
                }
            }
        }
        // Made now, in the folders the engine allowed, after its checkpoint.
        let folders = self.change_folders(run, &verdict.scope);
        // S2/H9: code written by another computer must not run here under trust given
        // before. Trust and saved command approvals for every project end before the
        // change is made (if that cannot be saved, nothing is changed) and again after it.
        let remote = run.setup.destination().remote;
        let mut change_id = 0;
        // F5: under the launch lock, so a program approved here either starts first or sees
        // this change and refuses.
        if remote
            && let Err(error) = {
                let _held = crate::permissions::mode::launch_lock();
                self.settings.update(|s| {
                    change_id = crate::permissions::mode::begin_remote_change(s, &folders);
                })
            }
        {
            let text =
                format!("Refused: could not save project trust ({error}), so nothing was changed.");
            change["applied"] = Value::Bool(false);
            return finish(
                Verdict {
                    decision: Decision::Deny,
                    reason: "Could not save project trust.".into(),
                    ..verdict
                },
                answer,
                false,
                JsonValue::from(plan.path.as_str()),
                first_line(&text),
                text,
                Some(change),
                sink,
            );
        }
        let applied = edits::apply(
            &plan,
            &folders,
            &TaskCtx {
                store: &self.checkpoints,
                chat: &run.chat_id,
                task: &run.assistant_id,
                cancel: Some(cancel),
            },
        );
        // A failed save leaves the change recorded as in progress: launch ends trust again.
        if remote {
            let _held = crate::permissions::mode::launch_lock();
            let _ = self.settings.update(|s| {
                crate::permissions::mode::end_remote_change(s, change_id, &folders);
            });
        }
        change["task"] = Value::from(run.assistant_id.as_str());
        change["steps"] = json!(applied.steps);
        change["applied"] = Value::Bool(!applied.steps.is_empty());
        change["undone"] = Value::Bool(false);
        let (ok, summary, output) = match &applied.error {
            None => (true, plan.summary(), plan.done_text.clone()),
            Some(e) if applied.steps.is_empty() => (false, first_line(e), e.clone()),
            Some(e) => (
                false,
                first_line(e),
                format!(
                    "{e} ({} step(s) of it were made before it stopped; the user can undo them.)",
                    applied.steps.len()
                ),
            ),
        };
        finish(
            verdict,
            answer,
            ok,
            JsonValue::from(plan.path.as_str()),
            summary,
            output,
            Some(change),
            sink,
        )
    }

    /// H2 `chat_undo`: undoes one change (`step`) of a reply, or all of them (`step: None`),
    /// newest first, and marks them on the saved reply. The owner's own action from the reply;
    /// it only puts back what the model changed, inside the workspace folders as they are now,
    /// and refuses (saying why) wherever a file changed since.
    pub fn undo_changes(
        &self,
        chat_id: &str,
        message_id: &str,
        step: Option<u32>,
    ) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        if !is_valid_message_id(message_id) {
            return Err("Invalid message id".to_owned());
        }
        let chat = self
            .store
            .get(chat_id)
            .map_err(store_error)?
            .ok_or_else(|| super::NOT_FOUND.to_owned())?;
        // S15: a reply of a branch not shown is undone only while nothing is being written in
        // this chat: the reply being written is not on its line, and its changes aren't saved yet.
        let hidden = !chat.messages().iter().any(|m| m.id() == message_id);
        let _held = if hidden {
            Some(self.claim(chat_id)?)
        } else {
            None
        };
        let settings = self.settings.get().ok();
        let folders = self
            .permissions
            .state_for(Some(chat_id), settings.as_ref())
            .workspace;
        let others = self.recorded(&chat).other_changes(message_id);
        let report = edits::undo_beside(
            &self.checkpoints,
            &folders,
            chat_id,
            message_id,
            step,
            &|s| others.iter().find_map(|o| o.keeps(s)),
            false,
        )?;
        let undone = report.undone.clone();
        let task = self.checkpoints.task(message_id)?;
        let steps_now: Vec<u32> = task
            .as_ref()
            .map(|t| {
                t.steps
                    .iter()
                    .filter(|s| s.undone)
                    .map(|s| s.step)
                    .collect()
            })
            .unwrap_or_default();
        // The saved reply's changes say which steps are undone now.
        let saved = self
            .store
            .update(chat_id, |c| {
                let mut changed = false;
                for m in c.messages_mut().iter_mut() {
                    if m.id() == message_id {
                        changed |= mark_undone(m, message_id, &steps_now);
                    }
                }
                // S15: a reply of a branch not shown is marked where it is stored.
                if c.branch_messages().iter().any(|m| m.id() == message_id) {
                    c.map_branch_messages(|m| {
                        if m.id() == message_id {
                            changed |= mark_undone(m, message_id, &steps_now);
                        }
                    });
                }
                changed
            })
            .map_err(store_error)?;
        let message = saved.and_then(|c| {
            c.messages()
                .iter()
                .find(|m| m.id() == message_id)
                .map(message_json)
        });
        Ok(json!({
            "undone": undone,
            "refused": report
                .refused
                .iter()
                .map(|(s, why)| json!({ "step": s, "reason": why }))
                .collect::<Vec<_>>(),
            "steps": task.map(|t| t.steps.iter().map(|s| s.to_json(message_id)).collect::<Vec<_>>()),
            "message": message,
        }))
    }
}

/// Marks the reply's changes whose steps are all undone now (`change.undone`), and lists the
/// undone steps of each (`change.undoneSteps`). Returns whether anything changed.
fn mark_undone(m: &mut Message, task: &str, undone: &[u32]) -> bool {
    let Some(JsonValue::Array(mut lookups)) = m.get("lookups").cloned() else {
        return false;
    };
    let mut changed = false;
    for l in lookups.iter_mut() {
        let Some(change) = l
            .as_object_mut()
            .and_then(|o| o.get_mut("change"))
            .and_then(JsonValue::as_object_mut)
        else {
            continue;
        };
        if change.get("task").and_then(JsonValue::as_str) != Some(task) {
            continue;
        }
        let steps: Vec<u32> = change
            .get("steps")
            .and_then(JsonValue::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(JsonValue::as_u64)
                    .filter_map(|n| u32::try_from(n).ok())
                    .collect()
            })
            .unwrap_or_default();
        if steps.is_empty() {
            continue;
        }
        let done: Vec<u32> = steps
            .iter()
            .copied()
            .filter(|s| undone.contains(s))
            .collect();
        let all = done.len() == steps.len();
        let was = change.get("undone").and_then(JsonValue::as_bool) == Some(true);
        let was_steps = change
            .get("undoneSteps")
            .and_then(JsonValue::as_array)
            .map_or(0, Vec::len);
        if was != all || was_steps != done.len() {
            change.insert("undone", all);
            change.insert(
                "undoneSteps",
                JsonValue::Array(
                    done.iter()
                        .map(|n| JsonValue::from(u64::from(*n)))
                        .collect(),
                ),
            );
            changed = true;
        }
    }
    if changed {
        m.set("lookups", JsonValue::Array(lookups));
    }
    changed
}
