use super::{
    ChatService, Sink, ask,
    turn::{TurnRun, record_json},
};
use crate::chat::request_record;
use crate::dev::commands::{self, NAME, Plan};
use crate::permissions::engine::{
    CallFacts, Verdict, after_outside, call_scope, command_verdict_for, evaluate,
};
use crate::permissions::model::{Capability, Decision};
use observatory_chats::{JsonObject, JsonValue, new_message_id, now_iso};
use observatory_ollama::CancelToken;
use serde_json::{Value, json};

/// H9: why a command card answered after another computer's change was refused.
const CHANGED_WHILE_WAITING: &str = "Files may have changed on another computer while this waited, so it was not run. Try again for a fresh approval.";

/// A workspace folder was removed between the decision and the program's start.
const FOLDERS_CHANGED: &str =
    "The workspace folders changed just before the command started, so it was not run.";

pub(super) struct CommandOutcome {
    pub id: String,
    pub verdict: Verdict,
    pub answer: Option<&'static str>,
    pub lookup: JsonValue,
    pub result: Value,
    pub model: String,
    pub launched: bool,
}

impl ChatService {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn command_call(
        &self,
        run: &TurnRun,
        (args, original): (&Value, &Value),
        budget: (usize, usize),
        limits: &Value,
        read_only: bool,
        cancel: &CancelToken,
        sink: &mut Sink,
    ) -> CommandOutcome {
        let id = new_message_id();
        let chat = run.chat_id.as_str();
        let destination = run.setup.destination();
        let (used, max) = budget;
        // The folders a command may use right now, with what they were read from.
        let current = || {
            let settings = self.settings.get().ok();
            let state = self.turn_policy(chat, &run.setup, settings.as_ref());
            let workspace = if destination.remote {
                state.folders_for(Capability::Execute)
            } else {
                state.workspace.clone()
            };
            (settings, state, workspace)
        };
        let decide = |plan: Option<&Plan>| {
            let (settings, state, workspace) = current();
            let scope = call_scope(&workspace, NAME, args);
            let mut verdict = evaluate(
                &state,
                &CallFacts {
                    tool: NAME,
                    offered: !destination.remote || run.setup.commands,
                    scope: &scope,
                    lookups_used: used,
                    max_lookups: max,
                    overwrite: false,
                    task_folders: &[],
                },
            );
            let mut safe_git = false;
            if let Some(plan) = plan
                && verdict.decision != Decision::Deny
            {
                let same_place = commands::working_folder(&workspace, args)
                    .is_ok_and(|p| p.abs == plan.place.abs && p.root == plan.place.root);
                if !same_place {
                    verdict.decision = Decision::Deny;
                    verdict.rule = "workspaceChanged";
                    verdict.reason = "The working folder changed while this command waited.".into();
                } else if let Some(settings) = settings {
                    let mode = if read_only {
                        crate::permissions::mode::Mode::Plan
                    } else {
                        state.mode
                    };
                    verdict =
                        command_verdict_for(verdict, plan, &settings, mode, destination.remote);
                    safe_git = verdict.rule == "safeGit";
                }
            }
            // D20: after a plug-in's result every command asks, Bypass and trust included.
            // What may run stays the same: restricted Git is still run restricted.
            let verdict = after_outside(verdict, run.outside.as_ref(), state.mode);
            (verdict, workspace, safe_git)
        };

        let (mut verdict, workspace, _) = decide(None);
        let mut lookup = JsonObject::new();
        lookup.insert("id", id.as_str());
        lookup.insert("tool", NAME);
        lookup.insert("args", JsonValue::from(original.clone()));
        lookup.insert("at", now_iso());
        let mut answer = None;
        let mut launched = false;
        let mut command = args.clone();
        let (status, model) = 'result: {
            if verdict.decision == Decision::Deny {
                break 'result ("refused", format!("Refused: {}", verdict.reason));
            }
            let plan = match Plan::prepare(&workspace, args) {
                Ok(plan) => plan,
                Err(e) => {
                    verdict.decision = Decision::Deny;
                    verdict.rule = "invalidCommand";
                    verdict.reason = e;
                    break 'result ("refused", format!("Refused: {}", verdict.reason));
                }
            };
            command = plan.details();
            if args != original {
                command["original"] = original.clone();
            }
            verdict = decide(Some(&plan)).0;
            // Owner mode answers asks in the bench runner. Still check commands the engine
            // would launch without asking.
            #[cfg(test)]
            if let Some((root, approvals)) = &self.bench_workspace
                && verdict.decision != Decision::Deny
                && (*approvals == crate::bench::Approvals::Strict
                    || verdict.decision == Decision::Allow)
                && verdict.rule != "safeGit"
                && !crate::bench::command_inside(
                    &json!({"scope": {"kind": "command"}, "args": &command}),
                    root,
                    *approvals,
                )
            {
                verdict.decision = Decision::Deny;
                verdict.rule = "benchScope";
                verdict.reason =
                    "The bench only launches supported tests inside the task copy.".into();
            }
            // F5: the remote change count the Allow once answer was given under.
            let mut answered_at = None;
            if verdict.decision == Decision::Ask {
                let trust = (verdict.rule == "trustProject")
                    .then(|| plan.project_check())
                    .flatten();
                // H9: the remote change count this card was shown under (read with its note).
                // A change or command from another computer while it waits (another chat in the
                // same folder, say) ends the wait, and an answer that arrives first is refused.
                let snapshot = self.settings.get().ok();
                let generation = snapshot
                    .as_ref()
                    .map(crate::permissions::mode::change_generation);
                let unchanged = || {
                    self.settings
                        .get()
                        .ok()
                        .map(|s| crate::permissions::mode::change_generation(&s))
                        == generation
                };
                // Whatever rule asks (Manual's plain ask too), say when another computer
                // changed this project since it was trusted or a command was saved for it.
                // The folder it was looked up for is the one Allow once marks as checked.
                let note = snapshot.as_ref().and_then(|s| {
                    let folder = plan
                        .project_check()
                        .map_or_else(|| plan.place.abs.clone(), |(_, project)| project);
                    crate::permissions::mode::command_note(s, &folder, &plan.place.root)
                });
                let scope = ask::AskScope {
                    profile: verdict.profile.id().into(),
                    capability: "execute".into(),
                    folders: verdict.scope.clone(),
                    rule: verdict.rule.into(),
                    remote_origin: destination.remote.then(|| destination.origin.clone()),
                    changed_since: note.as_ref().map(|(change, _)| *change),
                    outside: run.outside.clone(),
                    plugin: None,
                    memory: None,
                };
                let still_allowed = || {
                    let fresh = decide(Some(&plan)).0;
                    unchanged()
                        && fresh.decision != Decision::Deny
                        && (scope.rule != "trustProject"
                            || matches!(fresh.rule, "trustProject" | "trustedProject")
                                && trust == plan.project_check())
                };
                match self.ask_lookup(
                    chat,
                    &id,
                    NAME,
                    &command,
                    &scope,
                    None,
                    cancel,
                    sink,
                    &still_allowed,
                ) {
                    // Answered after another computer's change, before the recheck saw it.
                    Ok(ask::Answer::TrustProject | ask::Answer::Once) if !unchanged() => {
                        answer = Some("revoked");
                        verdict.decision = Decision::Deny;
                        verdict.reason = CHANGED_WHILE_WAITING.into();
                        break 'result ("refused", format!("Refused: {}", verdict.reason));
                    }
                    Ok(ask::Answer::TrustProject)
                        if scope.rule == "trustProject"
                            && still_allowed()
                            && !cancel.is_cancelled() =>
                    {
                        let Some((runner, project)) = trust else {
                            verdict.decision = Decision::Deny;
                            verdict.reason =
                                "The project changed while approval was pending.".into();
                            break 'result ("refused", format!("Refused: {}", verdict.reason));
                        };
                        let mut stale = false;
                        let mut running = false;
                        if let Err(error) = self.settings.update(|s| {
                            use crate::permissions::mode::{self, Mode};
                            // Checked again as trust is saved, under the settings lock.
                            if Some(mode::change_generation(s)) != generation {
                                stale = true;
                                return;
                            }
                            // A step from another computer still running may write after this.
                            if mode::remote_step_running(s) {
                                running = true;
                                return;
                            }
                            if self.permissions.mode_for(Some(chat), s) != Mode::Auto
                                || !self
                                    .permissions
                                    .state_for(Some(chat), Some(s))
                                    .workspace
                                    .contains(&plan.place.root.to_string_lossy().into_owned())
                            {
                                return;
                            }
                            mode::grant_trust(s, runner, &project);
                        }) {
                            verdict.decision = Decision::Deny;
                            verdict.reason = format!("Could not save project trust: {error}");
                            break 'result ("refused", format!("Refused: {}", verdict.reason));
                        }
                        if running {
                            answer = Some("revoked");
                            verdict.decision = Decision::Deny;
                            verdict.reason = crate::permissions::mode::REMOTE_STEP_RUNNING.into();
                            break 'result ("refused", format!("Refused: {}", verdict.reason));
                        }
                        if stale {
                            answer = Some("revoked");
                            verdict.decision = Decision::Deny;
                            verdict.reason = CHANGED_WHILE_WAITING.into();
                            break 'result ("refused", format!("Refused: {}", verdict.reason));
                        }
                        answer = Some("trustProject");
                    }
                    Ok(ask::Answer::Once) => {
                        answer = Some("once");
                        answered_at = generation;
                        // F5: a step from another computer still running may be writing to
                        // these files; a one-off local run waits until it has finished.
                        if !destination.remote
                            && self
                                .settings
                                .get()
                                .map_or(true, |s| crate::permissions::mode::remote_step_running(&s))
                        {
                            answer = Some("revoked");
                            verdict.decision = Decision::Deny;
                            verdict.reason = crate::permissions::mode::REMOTE_STEP_RUNNING.into();
                            break 'result ("refused", format!("Refused: {}", verdict.reason));
                        }
                        // You saw the "may have changed" note and chose to run it.
                        use crate::permissions::mode::{self, RemoteChange};
                        if let Some((RemoteChange::Allowed | RemoteChange::Changed, folder)) = &note
                        {
                            let _ = self.settings.update(|s| {
                                if Some(mode::change_generation(s)) == generation {
                                    mode::clear_approval_change(s, folder);
                                }
                            });
                        }
                    }
                    Ok(_) => {
                        verdict.decision = Decision::Deny;
                        verdict.reason = "The command needs an Allow once answer.".into();
                        break 'result ("refused", format!("Refused: {}", verdict.reason));
                    }
                    Err(refusal) => {
                        answer = Some(match refusal.output {
                            ask::STOPPED => "stopped",
                            ask::TIMED_OUT => "timeout",
                            ask::REVOKED => "revoked",
                            _ => "deny",
                        });
                        verdict.decision = Decision::Deny;
                        verdict.reason = refusal.summary.into();
                        break 'result ("refused", format!("Refused: {}", verdict.reason));
                    }
                }
            }
            #[cfg(test)]
            crate::test_support::pauses::hit("answered", &plan.place.root);
            // F5: the decision is bound to the change count it was made under, through to the
            // program's start. An Allow once answer counts only while that count is unchanged.
            let decided_at = self
                .settings
                .get()
                .ok()
                .map(|s| crate::permissions::mode::change_generation(&s));
            let (fresh, workspace_now, safe_git) = decide(Some(&plan));
            verdict = fresh;
            let plan = plan.within(&workspace_now, destination.remote);
            if answer == Some("once") && decided_at != answered_at {
                answer = Some("revoked");
                verdict.decision = Decision::Deny;
                verdict.reason = CHANGED_WHILE_WAITING.into();
                break 'result ("refused", format!("Refused: {}", verdict.reason));
            }
            let mut approved_at = decided_at;
            if verdict.decision == Decision::Ask && answer == Some("once") {
                verdict.decision = Decision::Allow;
                verdict.reason = "You chose Allow once.".into();
            }
            if verdict.decision != Decision::Allow || cancel.is_cancelled() {
                if cancel.is_cancelled() {
                    verdict.reason = "The reply stopped before the command started.".into();
                }
                verdict.decision = Decision::Deny;
                break 'result ("refused", format!("Refused: {}", verdict.reason));
            }

            // S2/H9: a command from another computer may change project files. Trust and
            // saved command approvals for every project end before it starts (nothing
            // runs if that cannot be saved) and again once it has finished, in case trust was
            // given while it ran.
            // F5: explicit Bypass and restricted read-only Git are the documented exceptions
            // to the approval check at launch. (Bypass still has its folders checked there;
            // read-only Git may change none.)
            let checked_launch = !safe_git && verdict.rule != "bypass";
            let remote_run = destination.remote && !safe_git;
            let changed = [plan.place.root.to_string_lossy().into_owned()];
            let mut run_id = 0;
            if remote_run {
                let _held = crate::permissions::mode::launch_lock();
                let mut stale = false;
                if let Err(error) = self.settings.update(|s| {
                    if checked_launch
                        && Some(crate::permissions::mode::change_generation(s)) != approved_at
                    {
                        stale = true;
                        return;
                    }
                    run_id = crate::permissions::mode::begin_remote_change(s, &changed);
                }) {
                    verdict.decision = Decision::Deny;
                    verdict.reason = format!("Could not save project trust: {error}");
                    break 'result ("refused", format!("Refused: {}", verdict.reason));
                }
                if stale {
                    verdict.decision = Decision::Deny;
                    verdict.reason = crate::permissions::mode::CHANGED_BEFORE_START.into();
                    break 'result ("refused", format!("Refused: {}", verdict.reason));
                }
                // Its own start is the change this run is checked against.
                approved_at = Some(run_id);
            }
            lookup.insert("status", "running");
            lookup.insert("command", JsonValue::from(command.clone()));
            lookup.insert("summary", format!("Running {}", plan.program));
            sink(json!({ "type": "lookup", "lookup": record_json(&lookup) }));
            let refused_at_launch = std::cell::RefCell::new(None);
            let still_approved = || -> Result<(), String> {
                let checked = if !checked_launch {
                    Ok(())
                } else {
                    self.settings
                        .get()
                        .map_err(|e| format!("Could not check the approval before starting: {e}"))
                        .and_then(|s| {
                            crate::permissions::mode::launch_still_approved(
                                &s,
                                approved_at,
                                !destination.remote,
                            )
                            .map_err(str::to_owned)
                        })
                };
                // What it may change was settled from this list, in every mode.
                let checked = checked.and_then(|()| {
                    let now = current().2;
                    if workspace_now.iter().all(|folder| now.contains(folder)) {
                        Ok(())
                    } else {
                        Err(FOLDERS_CHANGED.to_owned())
                    }
                });
                if let Err(reason) = &checked {
                    *refused_at_launch.borrow_mut() = Some(reason.clone());
                }
                checked
            };
            let output = if safe_git {
                commands::run_readonly_git(&plan, limits, cancel)
            } else {
                commands::run_checked(&plan, limits, cancel, &still_approved)
            };
            // A failed save leaves the run recorded as in progress: launch ends trust again.
            if remote_run {
                let _held = crate::permissions::mode::launch_lock();
                let _ = self.settings.update(|s| {
                    crate::permissions::mode::end_remote_change(s, run_id, &changed);
                });
            }
            if let Some(reason) = refused_at_launch.into_inner() {
                if answer == Some("once") {
                    answer = Some("revoked");
                }
                verdict.decision = Decision::Deny;
                verdict.reason = reason;
                break 'result ("refused", format!("Refused: {}", verdict.reason));
            }
            launched = output.launched;
            command = output.details;
            (output.status, output.model)
        };

        if !command.is_object() {
            command = json!({});
        }
        let model = if args != original {
            command["original"] = original.clone();
            format!(
                "Original: {}\nCorrected: {}\n{model}",
                commands::describe(original),
                commands::describe(args),
            )
        } else {
            model
        };
        command["status"] = json!(status);
        if status == "refused" {
            command["error"] = json!(verdict.reason);
        }
        let summary = match command["exitCode"].as_i64() {
            Some(0) => "Exited successfully".to_owned(),
            Some(code) => format!("Exited with code {code}"),
            None if status == "refused" => "Not run".into(),
            None if status == "exited" => "Terminated".into(),
            None if status == "killed" || status == "timed out" => {
                command["error"].as_str().unwrap_or(status).to_owned()
            }
            None if status == "failed" => "Command failed".into(),
            None => "Stopped".into(),
        };
        lookup.insert("command", JsonValue::from(command));
        lookup.insert(
            "status",
            if status == "refused" {
                "refused"
            } else {
                "done"
            },
        );
        lookup.insert("summary", summary);
        lookup.insert(
            "ok",
            lookup
                .get("command")
                .and_then(JsonValue::as_object)
                .and_then(|c| c.get("exitCode"))
                .and_then(JsonValue::as_u64)
                == Some(0),
        );
        lookup.insert(
            "permission",
            JsonValue::from(crate::permissions::engine::verdict_json(&verdict, &[])),
        );
        lookup.insert("output", model.as_str());
        sink(json!({ "type": "lookup", "lookup": record_json(&lookup) }));
        let result = request_record::result_value(NAME, ("lookupId", &id), status, &model);
        CommandOutcome {
            id,
            verdict,
            answer,
            lookup: JsonValue::Object(lookup),
            result,
            model,
            launched,
        }
    }
}
