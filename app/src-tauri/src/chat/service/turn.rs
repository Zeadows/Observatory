//! A running reply: `start`, the tool loop (ask, run read-only lookups or skill loads, ask
//! again), the caps on tool calls and reply size, the stored stats, saving and the log line.

use super::request::{Prepared, chars_of_extra};
use super::toolcheck::{self, Check, StopReason};
use super::{
    ChatService, Sink, TurnGuard, TurnPlan, agent, ask, context_limits, en_gb, js_len,
    message_json, summary_of, versions_json,
};
use crate::applog;
use crate::chat::context::{self, Active};
use crate::chat::request_body;
use crate::chat::request_record::{self, RequestRecord, Round};
use crate::chat::tool_permissions::REMEMBER_TOOL;
use crate::dev::tools::{self as dev_tools, js_slice};
use crate::dev::{
    code_checks, commands, context as workspace_context, edits, effort::Effort, policy,
};
use crate::events::EventKind;
use crate::permissions::engine::{
    CallFacts, Came, Outside, TOOL_TIMEOUT, Verdict, after_outside, call_scope, evaluate,
    verdict_json,
};
use crate::permissions::model::{Capability, Decision};
use crate::settings::service::{Setup, model_options};
use crate::skills::session::{LOAD_SKILL, MAX_LOADS_PER_REPLY, SkillSession};
use observatory_chats::{AssistantReply, JsonObject, JsonValue, Message, new_message_id, now_iso};
use observatory_core::gpu::{ActiveEnergy, GpuReader};
use observatory_ollama::{
    CancelToken, ChatEvent, ContextLimits, ErrorKind, FinishReason, HistoryMessage,
    MAX_REPLY_BYTES, OllamaError, SummarySpan, TurnOutcome, TurnStats, overflow_detail,
};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const FINAL_ANSWER: &str = "No steps left: give your final answer now.";
const FINAL_CHECK_STEPS: usize = 3;
const FINAL_CHECK_COMMANDS: usize = 2;

#[derive(Default)]
struct WholeRewrites {
    since_check: std::collections::HashSet<String>,
    warned: std::collections::HashSet<String>,
}

impl WholeRewrites {
    fn applied(&mut self, path: String) {
        self.since_check.insert(path);
    }

    fn hold(&mut self, path: &str) -> bool {
        self.since_check.contains(path) && self.warned.insert(path.to_owned())
    }

    fn checked(&mut self) {
        self.since_check.clear();
    }

    fn scheduled_checks(&mut self, steps: &[JsonValue]) {
        if steps.iter().any(|step| {
            step.as_object()
                .and_then(|step| step.get("command"))
                .and_then(JsonValue::as_object)
                .and_then(|command| command.get("launched"))
                .and_then(JsonValue::as_bool)
                == Some(true)
        }) {
            self.checked();
        }
    }
}

#[cfg(test)]
mod reserve_tests {
    use super::*;

    #[test]
    fn reserve_names_the_requested_flags_and_protects_the_last_command() {
        let mut test =
            agent::requested_tests("Run `cargo test --locked --offline -- --include-ignored`.")
                .remove(0);
        test["cwd"] = json!(".");
        let note = final_check_note(3, std::slice::from_ref(&test));
        assert!(
            note.contains("3 steps left. Run `cargo test --locked --offline -- --include-ignored`")
        );
        let check = json!({"program": "cargo", "args": ["check"]});
        let status = json!({"program": "git", "args": ["status"]});
        assert!(reserved_command_note(true, 1, true, &test).is_none());
        assert!(reserved_command_note(true, 2, true, &check).is_none());
        assert!(reserved_command_note(true, 1, true, &check).is_some());
        assert!(reserved_command_note(false, 2, true, &status).is_some());
        assert!(reserved_command_note(false, 2, false, &status).is_none());
    }

    #[test]
    fn a_type_only_coercion_is_not_a_command_correction() {
        let def = json!({"type": "function", "function": {
            "name": "run_command", "description": "Run a command.",
            "parameters": {"type": "object", "properties": {
                "program": {"type": "string"},
                "args": {"type": "array", "items": {"type": "string"}},
                "cwd": {"type": "string"},
                "seconds": {"type": "integer"},
            }, "required": ["program", "args", "cwd"]},
        }});
        let offered = ["run_command".to_owned()];
        let mut checks = CallChecks::default();
        let call =
            |args: Value| json!({"program": "node", "args": args, "cwd": ".", "seconds": "40"});
        // "40" read as 40 is the same command, so nothing is shown as corrected.
        match checks.pre(
            "run_command",
            &call(json!(["run-tests.mjs"])),
            &offered,
            std::slice::from_ref(&def),
            &[],
        ) {
            Pre::Normal(args) => assert_eq!(args["seconds"], 40),
            other => panic!("{other:?}"),
        }
        // A real fix still shows the command as checked beside the corrected one.
        match checks.pre(
            "run_command",
            &call(json!(["node", "other.mjs"])),
            &offered,
            std::slice::from_ref(&def),
            &[],
        ) {
            Pre::Preflight { args, original, .. } => {
                assert_eq!(original["args"], json!(["node", "other.mjs"]));
                assert_eq!(original["seconds"], 40);
                assert_eq!(args["args"], json!(["other.mjs"]));
            }
            other => panic!("{other:?}"),
        }
    }
}

fn pending_final_tests(
    lookups: &[JsonValue],
    projects: &std::collections::BTreeSet<String>,
    requested: Option<&Value>,
) -> Option<Vec<Value>> {
    let requested = requested.filter(|_| projects.len() == 1);
    let mut pending = Vec::new();
    let mut unknown = false;
    for project in projects {
        match agent::test_command(project, requested) {
            Some(test) if !agent::ran_requested_test(lookups, &test) => pending.push(test),
            Some(_) => {}
            None => {
                unknown |= agent::test_status(
                    lookups,
                    &std::collections::BTreeSet::from([project.clone()]),
                ) != agent::TestStatus::Verified
            }
        }
    }
    (unknown || !pending.is_empty()).then_some(pending)
}

fn final_check_note(left: usize, tests: &[Value]) -> String {
    let steps = if left == 1 { "step" } else { "steps" };
    let commands = tests
        .iter()
        .filter_map(|test| {
            let program = test["program"].as_str()?;
            let args = test["args"]
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>();
            Some(format!("`{program} {}` in {}", args.join(" "), test["cwd"]))
        })
        .collect::<Vec<_>>();
    let command = if commands.is_empty() {
        "the requested test command".to_owned()
    } else {
        commands.join("; ")
    };
    format!(
        "You have {left} {steps} left. Run {command} now. If it fails, make a focused repair and rerun the tests."
    )
}

fn reserved_command_note(
    in_reserve: bool,
    left: usize,
    protect: bool,
    args: &Value,
) -> Option<String> {
    if agent::is_test(args) {
        return None;
    }
    let check = agent::is_check(args);
    if protect && left == 1 || !check && (in_reserve || protect && left <= FINAL_CHECK_COMMANDS) {
        return Some(
            "The remaining command slots are for verification. Run the requested tests.".into(),
        );
    }
    None
}
const TOOL_ROUND_TEXT_MAX: usize = 1500;

struct ReplyEnergy<'a> {
    gpu: Option<&'a GpuReader>,
    active: ActiveEnergy,
    inferred: bool,
    /// Game mode held the reply since the context was last resolved.
    paused: bool,
}

impl<'a> ReplyEnergy<'a> {
    fn new(gpu: Option<&'a GpuReader>) -> Self {
        Self {
            gpu,
            active: ActiveEnergy::default(),
            inferred: false,
            paused: false,
        }
    }

    fn begin(&mut self) {
        self.active
            .begin(self.gpu.and_then(GpuReader::energy_point));
    }

    fn end(&mut self) {
        self.active.end(self.gpu.and_then(GpuReader::energy_point));
    }

    fn wait(
        &mut self,
        game: &crate::game_mode::GameMode,
        cancel: &CancelToken,
        sink: &mut Sink,
    ) -> bool {
        game.wait(cancel, |paused| {
            if paused {
                self.paused = true;
                self.end();
                sink(json!({ "type": "game_pause", "paused": true }));
            } else {
                sink(json!({ "type": "game_pause", "paused": false }));
                if self.inferred && !cancel.is_cancelled() {
                    self.begin();
                }
            }
        })
    }

    fn finish(mut self) -> Option<f64> {
        self.end();
        self.inferred.then(|| self.active.watt_hours()).flatten()
    }
}

impl ChatService {
    /// Sends `start` (and any `/name` skill record), then streams and saves the reply on its
    /// own thread. LOCAL's `generate` up to its first request.
    pub(super) fn start_turn(
        self: &Arc<Self>,
        plan: TurnPlan,
        mut sink: Sink,
    ) -> Result<Value, String> {
        let TurnPlan {
            chat,
            setup,
            guard,
            user_message,
            replaced_id,
            mut skills,
            limits,
            permissions_note,
        } = plan;
        // Settings › Data won't delete Undo records of the folders this reply can change.
        guard.set_folders(&self.writable_folders(&setup));
        let started_at = now_iso();
        let Prepared {
            history,
            system_prompt,
            base_chars,
            parts,
            active,
            spans,
            history_plan,
            withheld,
        } = self.prepare(&chat, &setup, &mut skills, setup.details.vision);
        // Review step 1: the request itself never carries another machine's messages
        // without your saved choice (the send checks this before saving, too).
        if let super::switch::Plan::Ask { through } = &history_plan {
            return Err(super::switch::ask(&chat, setup.destination(), through));
        }
        let summaries: Vec<Value> = active.iter().map(Active::to_json).collect();
        let mut described =
            request_record::describe_messages(&chat, &history, &self.uploads, setup.details.vision);
        request_record::mark_summarised(&mut described, &summaries);
        let record = RequestRecord {
            started_at: started_at.clone(),
            model: setup.wire_model().to_owned(),
            destination: Some(setup.destination().origin.clone()),
            destination_address: setup.destination().address_id.clone(),
            server: setup.destination().is_server(),
            // The first request's switch; H1 records each request's own in its round.
            think: setup.details.thinking.then_some(setup.think_at(0)),
            // H1: the model's tool profile, and later the corrections and why lookups stopped.
            tools: setup.developer.then(|| {
                let mut tools = setup.tools.to_json();
                tools["budget"] = json!(setup.agent.lookups);
                tools["thinking"] = json!(setup.agent.thinking);
                tools
            }),
            options: setup.options.clone(),
            mode: if setup.developer { "developer" } else { "chat" }.to_owned(),
            system_text: system_prompt.clone(),
            system_parts: parts,
            system_note: skills.trimmed().map(str::to_owned),
            messages: described,
            // Stored instead of the list above, so the chat file grows linearly (S1a, F1).
            history: Some(request_record::HistoryRef::of(&chat, &history, &spans)),
            context_limit: setup.context_limit,
            vision: setup.details.vision,
            slash: skills.slash.as_ref().map(|s| s.name.clone()),
            summaries,
            history_choice: super::switch::record(&history_plan, setup.destination(), withheld),
            ..RequestRecord::default()
        };
        let outside = super::plugins::approved_outside(&chat);
        let dev = setup.developer;
        let skill_tool = skills.can_offer_tool();
        let mut run = TurnRun {
            chat_id: chat.id().to_owned(),
            history,
            system_prompt,
            base_chars,
            setup,
            skills,
            record,
            started_at,
            assistant_id: new_message_id(),
            request: Value::Null,
            summaries: spans,
            estimated_tokens: None,
            memory_message: None,
            knowledge_message: None,
            context_message: None,
            context_sources: Vec::new(),
            context_note: None,
            plugin_note: None,
            outside,
            compaction_note: None,
            failed_compaction: None,
            workspace_folders: Vec::new(),
            withheld,
        };
        // Built up front so a refused request fails before streaming.
        run.request = self.make_request(&run, &[], dev, skill_tool, 0)?;
        run.record.note_tools(&run.request);
        // S5: the pre-send estimate, kept with the record (the truncation check and the next
        // reply's calibration read it).
        let estimate = self.estimate_of(
            &chat,
            &run.history,
            &run.request,
            &active,
            &run.setup,
            limits,
        );
        run.estimated_tokens = estimate.get("tokens").and_then(Value::as_u64);
        run.record.estimate = Some(estimate);

        let mut start = json!({
            "type": "start",
            "chat": summary_of(&chat),
            "userMessage": user_message.as_ref().map(message_json),
            "replacedId": replaced_id,
            "assistantId": run.assistant_id,
            // S6a: the versions of the messages shown (an edit or a regenerate adds one).
            "versions": versions_json(&chat),
        });
        // S15: only when a new branch ended an approval or a mode.
        if let Some(note) = permissions_note {
            start["permissionsNote"] = Value::from(note);
        }
        sink(start.clone());
        for record in &run.skills.records {
            // /name, before the answer.
            sink(json!({ "type": "skill", "skill": record_json(record) }));
        }
        let service = Arc::clone(self);
        std::thread::Builder::new()
            .name("chat-turn".to_owned())
            .spawn(move || service.run_turn(run, guard, sink, chat, active, limits))
            .map_err(|e| format!("Could not start the reply: {e}"))?;
        Ok(start)
    }

    /// Do the workspace I/O on the cancellable worker, after Game mode releases the
    /// inference claim. Freeze the result before the first chat request.
    fn add_workspace_context(&self, run: &mut TurnRun, cancel: &CancelToken) {
        let setup = &run.setup;
        if !setup.developer || setup.destination().remote {
            return;
        }
        let folders = self.context_folders(&run.chat_id, &setup.folders);
        if folders.is_empty() {
            return;
        }
        let budget =
            workspace_context::budget(setup.agent.level, setup.context_limit, run.prompt_chars());
        let query = run
            .history
            .iter()
            .rev()
            .find(|message| message.role == "user")
            .map_or("", |message| message.content.as_str());
        let still_allowed = || self.context_folders(&run.chat_id, &folders) == folders;
        let mut prompt = workspace_context::workspace_prompt(
            &self.workspace_context,
            &self.client,
            &folders,
            workspace_context::Query {
                chat: &run.chat_id,
                text: query,
                allowance: budget,
                model: workspace_context::embedding_setting(&setup.settings),
                cpu_only: context::defaults_on(
                    &setup.settings,
                    workspace_context::EMBEDDING_CPU_KEY,
                ),
            },
            cancel,
            still_allowed,
        );
        // H5: the context goes in its own message right after the newest user message, never
        // in the system message. The system message and the earlier conversation then stay
        // byte-identical from one user turn to the next, so Ollama can reuse its cache.
        if let Some(text) = workspace_context::context_text(&prompt.map, &prompt.excerpts) {
            let message = format!(
                "[Observatory] Workspace context chosen for the message above: a repository map \
                 and excerpts. Files may have changed since; read a file before relying on its \
                 exact contents. {}",
                agent::data(&text)
            );
            prompt.record["sentChars"] = json!(js_len(&message));
            prompt.record["message"] = json!(message);
            run.context_message = Some(message);
            run.context_sources = prompt.sources;
        }
        run.record.workspace_context = Some(prompt.record);
        run.context_note = prompt.chat_note;
        run.workspace_folders = folders;
    }

    fn remove_revoked_context(&self, run: &mut TurnRun, body: &mut Value) -> bool {
        if run.context_message.is_none()
            || self.context_folders(&run.chat_id, &run.workspace_folders) == run.workspace_folders
        {
            return false;
        }
        if let Some(message) = run.context_message.take() {
            request_body::remove_workspace_context(body, &message);
        }
        true
    }

    /// Budgets never change the wire definitions. A lost capability can remove its tools.
    fn remove_revoked_tools(&self, run: &TurnRun, body: &mut Value) {
        if !run.tool_loop() || body.get("tools").is_none() {
            return;
        }
        let settings = self.settings.get().ok();
        let state = self.turn_policy(&run.chat_id, &run.setup, settings.as_ref());
        let has = |cap| !state.folders_for(cap).is_empty();
        if let Some(tools) = body["tools"].as_array_mut() {
            tools.retain(|tool| {
                let name = tool["function"]["name"].as_str().unwrap_or_default();
                if name == commands::NAME {
                    has(Capability::Execute)
                } else if name == REMEMBER_TOOL {
                    state.proposals
                } else if edits::is_write_tool(name) {
                    has(Capability::Write) && state.mode != crate::permissions::mode::Mode::Plan
                } else if run.setup.plugin_tool(name).is_some() {
                    // D20: switched off (the plug-in, the tool or the chat) while the reply runs.
                    self.decide(run, name, &json!({}), true, 0, 1, false, &[])
                        .decision
                        != Decision::Deny
                } else {
                    !dev_tools::TOOL_NAMES.contains(&name) || has(Capability::Read)
                }
            });
            if tools.is_empty() {
                body.as_object_mut().unwrap().remove("tools");
            }
        }
    }

    /// A later request can contain workspace paths and previous tool results. Recheck
    /// the remote connection and scope before each attempt can send that body.
    fn remote_request_allowed(&self, run: &TurnRun) -> bool {
        let setup = &run.setup;
        if !setup.destination().remote && !setup.destination().is_server() {
            return true;
        }
        let Ok(settings) = self.settings.get() else {
            return false;
        };
        if !setup.destination().remote {
            // A server on this PC has this PC's own rules, but turning it off ends its replies.
            return setup.destination().still_current(&self.settings, &settings);
        }
        if setup
            .destination()
            .workspace_access(&self.settings, &settings)
            .is_none()
        {
            return false;
        }
        // H11: a history choice changed meanwhile (Side Chat can ask during a reply) ends it.
        if !self.history_unchanged(
            &run.chat_id,
            setup.destination(),
            run.record.history_choice.as_ref(),
        ) {
            return false;
        }
        if !setup.developer {
            return true;
        }
        let state = self.turn_policy(&run.chat_id, setup, Some(&settings));
        // F3: every folder and capability this reply started with must still be granted, so a
        // folder removed meanwhile (even if added back) ends it while other folders remain.
        let still_granted = setup.remote_grants.iter().all(|(cap, folder)| {
            state.workspace.contains(folder)
                && state
                    .remote
                    .as_ref()
                    .is_some_and(|access| access.includes(*cap, folder))
        });
        still_granted
            && setup.folders.len() == state.workspace.len()
            && (!setup.reads || state.profile().grants_capability(Capability::Read))
            && (!setup.edits
                || state.profile().grants_capability(Capability::Write)
                    && state.mode != crate::permissions::mode::Mode::Plan)
            && (!setup.commands || state.profile().grants_capability(Capability::Execute))
    }

    /// Whether a game is detected for a reply that runs on this computer.
    fn playing(&self, setup: &Setup) -> bool {
        !setup.destination().remote
            && crate::game_mode::enabled(&setup.settings, crate::game_mode::ENABLED)
            && self.game.status().active()
    }

    /// The context for the request about to be sent: the size saved now (or the accepted
    /// "while gaming" size if `playing`), and the limit that follows from it. Everything else
    /// about the reply stays as it was accepted.
    fn resolve_dispatch_context(
        &self,
        setup: &mut Setup,
        limits: ContextLimits,
        playing: bool,
        cancel: &CancelToken,
    ) -> ContextLimits {
        let Ok(settings) = self.settings.get() else {
            return limits;
        };
        let name = &setup.details.name;
        let context = playing
            .then(|| crate::models::fit::gaming_context(&settings, name))
            .flatten()
            .map(|n| json!(n))
            .or_else(|| model_options(&settings, name).remove("num_ctx"));
        match context {
            Some(context) => setup.options.insert("num_ctx".into(), context),
            None => setup.options.remove("num_ctx"),
        };
        let mut details = setup.details.clone();
        details.name = setup.wire_model().to_owned();
        let limits = context_limits(setup.destination(), &setup.options, &details, cancel);
        setup.context_limit = Some(limits.effective);
        limits
    }

    /// Rebudget the first request around a shorter history or a different context, preserving
    /// a bound slash skill and any workspace message already retrieved for this turn.
    fn refresh_prompt(
        &self,
        run: &mut TurnRun,
        chat: &observatory_chats::Chat,
        active: &[Active],
        cancel: &CancelToken,
    ) {
        let old_history_chars = super::request::chars_of_history_with(&run.history, &run.summaries);
        run.summaries = context::spans(active);
        run.summaries.retain(|span| span.first >= run.withheld);
        let new_history_chars = super::request::chars_of_history_with(&run.history, &run.summaries);
        run.base_chars = run.base_chars.saturating_sub(old_history_chars) + new_history_chars;
        if run.skills.slash.is_none()
            && let Ok(mut skills) = self.skills_for(&run.setup, "", Some(chat.id()))
        {
            let prepared =
                self.prepare_history(chat, &run.setup, &mut skills, &run.history, &run.summaries);
            run.system_prompt = prepared.0;
            run.base_chars = prepared.2;
            run.record.system_text = run.system_prompt.clone();
            run.record.system_parts = prepared.1;
            run.record.system_note = skills.trimmed().map(str::to_owned);
            run.skills = skills;
        }
        self.refresh_memory(run, chat, cancel);
        self.refresh_knowledge(run, chat, cancel);
        if !run.workspace_folders.is_empty()
            && run.context_message.is_none()
            && run
                .record
                .workspace_context
                .as_ref()
                .is_some_and(|ctx| ctx["budget"].as_u64().is_some_and(|budget| budget < 100))
        {
            self.add_workspace_context(run, cancel);
        }
        // Like the initial request, choose the tools from the stable prefix before workspace context.
        run.skills.set_prompt_chars(run.base_chars);
        run.record.summaries = active.iter().map(Active::to_json).collect();
        run.record.messages = request_record::describe_messages(
            chat,
            &run.history,
            &self.uploads,
            run.setup.details.vision,
        );
        request_record::mark_summarised(&mut run.record.messages, &run.record.summaries);
        run.record.history = Some(request_record::HistoryRef::of(
            chat,
            &run.history,
            &run.summaries,
        ));
    }

    /// One log line per request: ids, how it ended, timings and token counts. Never the text
    /// of the message or the reply, and for a failure only its kind.
    fn log_turn(
        &self,
        chat_id: &str,
        model: &str,
        wall_ms: u128,
        outcome: &observatory_ollama::TurnOutcome,
    ) {
        let Some(log) = &self.log else { return };
        let s = &outcome.stats;
        let n = |v: Option<u64>| v.map_or_else(|| "-".to_owned(), |v| v.to_string());
        let rate = s
            .decode_tokens_per_sec
            .map_or_else(|| "-".to_owned(), |r| format!("{r:.1}"));
        let mut fields: Vec<(&str, applog::Value)> = vec![
            ("chat", chat_id.into()),
            ("model", model.into()),
            ("finish", format!("{:?}", outcome.reason).into()),
            ("wall_ms", wall_ms.into()),
            ("ttft_ms", n(s.time_to_first_token_ms).into()),
            ("total_ms", n(s.total_ms).into()),
            ("load_ms", n(s.load_ms).into()),
            ("prompt_eval_ms", n(s.prompt_eval_ms).into()),
            ("eval_ms", n(s.eval_ms).into()),
            ("prompt_tokens", n(s.prompt_tokens).into()),
            ("output_tokens", n(s.output_tokens).into()),
            ("tokens_per_sec", rate.into()),
        ];
        // For a failure only its kind, never its message (it can quote the prompt).
        if let Some(e) = &outcome.error {
            fields.push(("error_kind", format!("{:?}", e.kind).into()));
        }
        if outcome.reason == FinishReason::Failed {
            log.warn("chat", "turn", &fields);
        } else {
            log.info("chat", "turn", &fields);
        }
    }

    /// Ask, run permitted tools, and ask again until the model answers or the host closes the run.
    fn run_turn(
        &self,
        mut run: TurnRun,
        guard: TurnGuard,
        mut sink: Sink,
        chat: observatory_chats::Chat,
        active: Vec<Active>,
        mut limits: ContextLimits,
    ) {
        let started = Instant::now();
        let gpu = self.gpu.get().filter(|_| !run.setup.destination().remote);
        let provider = run.setup.destination().provider();
        let mut energy = ReplyEnergy::new(gpu);
        let cancel = guard.cancel.clone();
        let mut content = String::new();
        let mut thinking = String::new();
        let mut lookups: Vec<JsonValue> = Vec::new();
        // How many steps and skill records existed when each round's text ended, and its length.
        let mut marks: Vec<(usize, usize, usize)> = Vec::new();
        let mut extra: Vec<Value> = Vec::new();
        let mut replay = context::ReplayPayloads::default();
        let mut retry_retirements = Vec::new();
        let mut context_retry_used = false;
        let mut context_full = false;
        let mut last_good: Option<TurnStats> = None;
        // M1: every request's counts, summed (the message's `usage`).
        let mut all_rounds = super::round_usage::RoundUsage::default();
        let mut stopped = false;
        let mut error: Option<String> = None;
        let mut final_reason = FinishReason::Completed;
        let mut final_stats = TurnStats::default();
        // S5: the kind of failure the page can act on (a context overflow), with its detail.
        let mut failure: Option<(&str, Value)> = None;
        let mut with_tools = run.request.get("tools").is_some();
        // H3: the host schedules the first test command the user asked for; the final status
        // needs a pass of every one.
        let requested_tests = chat
            .messages()
            .iter()
            .rev()
            .find(|m| m.role() == "user")
            .map(|m| agent::requested_tests(m.content()))
            .unwrap_or_default();
        let requested_test = requested_tests.first().cloned();
        let max_lookups = usize::try_from(run.setup.max_lookups).unwrap_or(usize::MAX);
        // Security review 2026-12-09: every tool call counts, unknown and refused ones too.
        // H2: changes have their own budget (only when this chat may change files).
        let max_changes = if run.setup.edits {
            run.setup.agent.changes
        } else {
            0
        };
        let mut changes_used = 0usize;
        let command_limits = commands::settings_limits(&run.setup.settings);
        let max_commands = if run.setup.commands {
            run.setup.agent.commands
        } else {
            0
        };
        let mut commands_used = 0usize;
        let mut command_steps = 0usize;
        // H7: the cards for notes this reply has shown.
        let mut proposals_used = 0usize;
        // H2: the folders the owner allowed changes in for this reply ("Ask once per task").
        let mut task_folders: Vec<String> = Vec::new();
        let mut max_calls = max_tool_calls_per_reply(
            max_lookups
                .saturating_add(max_changes)
                .saturating_add(max_commands),
        );
        if run.setup.developer {
            max_calls = max_calls.min(run.setup.agent.steps);
        }
        let mut calls_used = 0usize;
        let mut final_only = false;
        let mut reads_open = true;
        let mut commands_open = true;
        let mut reserve_revision = 0;
        let mut whole_rewrites = WholeRewrites::default();
        let mut last_change = 0;
        let mut changed_projects = std::collections::BTreeSet::<String>::new();
        let mut verification = Vec::new();
        let code_check = code_checks::Setting::read(&run.setup.settings);
        let mut unchecked = std::collections::BTreeSet::new();
        let mut checked_revision = 0;
        let mut recovery_used = false;
        let mut review_done = false;
        let mut recovered_with_thinking = false;
        let mut planning = None;
        let mut provenance = Vec::new();
        let mut current = std::mem::take(&mut run.request);
        let mut chat = chat;
        let mut active = active;
        let per_token = context::calibration(&chat).chars_per_token;
        let mut skill_system_chars = js_len(&run.skills.system_block());
        let mut attachment_chars = context::attachment_chars(&chat, &run.history, &run.summaries);
        let mut initial_tools = current.get("tools").cloned();
        let mut context_removed = false;
        // H1: corrections sent, calls already made (to spot repeats), and why lookups stopped.
        let mut checks = CallChecks {
            edits: run.setup.edits,
            ..CallChecks::default()
        };

        if run.setup.developer {
            sink(json!({"type": "agent_phase", "phase": "plan"}));
        }
        for round_no in 0usize.. {
            let inference = loop {
                if !energy.wait(&self.game, &cancel, &mut sink) {
                    break None;
                }
                let claim = self.game.inference();
                if !self.game.status().active() {
                    break Some(claim);
                }
            };
            let Some(inference) = inference else {
                stopped = true;
                final_reason = FinishReason::Cancelled;
                break;
            };
            // A queued reply takes its context from what holds now, not from when it was sent:
            // before the workspace budget and the compaction threshold are worked out from it.
            let playing = self.playing(&run.setup);
            if std::mem::take(&mut energy.paused) || playing {
                let before = (run.setup.options.get("num_ctx").cloned(), limits);
                limits = self.resolve_dispatch_context(&mut run.setup, limits, playing, &cancel);
                if cancel.is_cancelled() {
                    stopped = true;
                    final_reason = FinishReason::Cancelled;
                    break;
                }
                if before != (run.setup.options.get("num_ctx").cloned(), limits) {
                    run.record.options = run.setup.options.clone();
                    run.record.context_limit = run.setup.context_limit;
                    if round_no == 0 {
                        self.refresh_prompt(&mut run, &chat, &active, &cancel);
                        skill_system_chars = js_len(&run.skills.system_block());
                        match self.make_request(
                            &run,
                            &[],
                            run.setup.developer,
                            run.skills.can_offer_tool(),
                            0,
                        ) {
                            Ok(body) => {
                                initial_tools = body.get("tools").cloned();
                                run.record.note_tools(&body);
                                current = body;
                            }
                            Err(problem) => {
                                error = Some(problem);
                                final_reason = FinishReason::Failed;
                                break;
                            }
                        }
                    } else {
                        set_num_ctx(&mut current, run.setup.options.get("num_ctx"));
                    }
                }
            }
            // D20: the plug-ins start here, on the worker, before the first request. Their tools
            // are then fixed for the whole reply.
            if round_no == 0
                && !run.setup.plugins.is_empty()
                && self.start_plugins(&mut run, &cancel, &mut sink)
            {
                match self.make_request(
                    &run,
                    &[],
                    run.setup.developer,
                    run.skills.can_offer_tool(),
                    0,
                ) {
                    Ok(body) => {
                        initial_tools = body.get("tools").cloned();
                        with_tools = initial_tools.is_some();
                        run.record.note_tools(&body);
                        current = body;
                    }
                    Err(problem) => {
                        error = Some(problem);
                        final_reason = FinishReason::Failed;
                        break;
                    }
                }
            }
            if round_no == 0 {
                self.add_memory(&mut run, &chat, &cancel);
                self.add_knowledge(&mut run, &chat, &cancel);
                self.add_workspace_context(&mut run, &cancel);
                if cancel.is_cancelled() {
                    stopped = true;
                    final_reason = FinishReason::Cancelled;
                    break;
                }
            }
            if round_no == 0 {
                // The first request was built before these existed (no tool messages yet).
                request_body::insert_contexts(&mut current, 0, run.contexts());
            }
            context_removed |= self.remove_revoked_context(&mut run, &mut current);
            if round_no == 0 {
                let mut estimate =
                    self.estimate_of(&chat, &run.history, &current, &active, &run.setup, limits);
                let needed = estimate["tokens"].as_u64().unwrap_or(0)
                    + estimate["reserve"].as_u64().unwrap_or(0);
                let auto_compact = super::compact::should_compact(&run.setup, limits, needed);
                let summary_history = (auto_compact && run.setup.details.vision)
                    .then(|| crate::uploads::service::expand_history(&self.uploads, &chat, false));
                let summary_history = summary_history.as_deref().unwrap_or(&run.history);
                if auto_compact
                    && let Some(range) =
                        super::compact::compact_range(&chat, summary_history, &active, limits, true)
                {
                    sink(json!({"type": "compacting"}));
                    match self.compact_older(
                        &chat,
                        summary_history,
                        &run.setup,
                        limits,
                        &cancel,
                        range,
                        true,
                    ) {
                        Ok((updated, compaction)) => {
                            chat = updated;
                            active = context::active(&chat);
                            self.refresh_prompt(&mut run, &chat, &active, &cancel);
                            skill_system_chars = js_len(&run.skills.system_block());
                            attachment_chars =
                                context::attachment_chars(&chat, &run.history, &run.summaries);
                            run.record.compaction = Some(json!({
                                "automatic": true,
                                "summaryId": compaction["summaryId"],
                                "count": compaction["count"],
                            }));
                            let note = format!(
                                "Automatically compacted {} older messages. The originals are kept.",
                                compaction["count"].as_u64().unwrap_or(0)
                            );
                            sink(
                                json!({"type": "compaction", "note": note, "summaries": super::compact::summaries_reply(&chat)["summaries"]}),
                            );
                            run.compaction_note = Some(note);
                            match self.make_request(
                                &run,
                                &[],
                                run.setup.developer,
                                run.skills.can_offer_tool(),
                                0,
                            ) {
                                Ok(body) => {
                                    initial_tools = body.get("tools").cloned();
                                    run.record.note_tools(&body);
                                    current = body;
                                }
                                Err(problem) => {
                                    error = Some(problem);
                                    final_reason = FinishReason::Failed;
                                    break;
                                }
                            }
                            estimate = self.estimate_of(
                                &chat,
                                &run.history,
                                &current,
                                &active,
                                &run.setup,
                                limits,
                            );
                        }
                        Err(problem) if !cancel.is_cancelled() => {
                            run.failed_compaction =
                                Some(context::failed_range(&chat, range.0, range.1));
                            let note = format!("Automatic compaction was skipped. {problem}");
                            sink(json!({"type": "compaction", "note": note}));
                            run.compaction_note = Some(note);
                        }
                        Err(_) => {}
                    }
                    if cancel.is_cancelled() {
                        stopped = true;
                        final_reason = FinishReason::Cancelled;
                        break;
                    }
                    // Read approval may have changed while the summary was running.
                    if self.remove_revoked_context(&mut run, &mut current) {
                        context_removed = true;
                        estimate = self.estimate_of(
                            &chat,
                            &run.history,
                            &current,
                            &active,
                            &run.setup,
                            limits,
                        );
                    }
                }
                run.estimated_tokens = estimate.get("tokens").and_then(Value::as_u64);
                run.record.estimate = Some(estimate);
            }
            self.remove_revoked_tools(&run, &mut current);
            for prior in &run.record.rounds {
                for retirement in &prior.retired {
                    retirement.apply(&mut current, extra.len());
                }
            }
            let mut retired = std::mem::take(&mut retry_retirements);
            if run.setup.context_limit.is_some_and(|capacity| {
                let estimate =
                    context::measure(&current, attachment_chars, 0).tokens(context::Calibration {
                        chars_per_token: per_token,
                        ..context::Calibration::default()
                    });
                context::low_headroom(estimate, capacity)
            }) {
                retired.extend(replay.retire(&mut current, extra.len()));
            }
            let original_chars = chars_of_extra(&extra);
            let replayed_chars = current["messages"]
                .as_array()
                .map_or(original_chars, |messages| {
                    chars_of_extra(&messages[messages.len().saturating_sub(extra.len())..])
                });
            let retired_chars = original_chars.saturating_sub(replayed_chars);
            let round_started = Instant::now();
            let round_text_from = content.len();
            let round_thinking_from = thinking.len();
            let mut round = Round {
                tools_offered: offered_names(&current),
                extra_messages: extra.len(),
                retired,
                stable_prefix: if round_no == 0 && run.record.compaction.is_some() {
                    Some(false)
                } else {
                    (run.setup.developer && round_no > 0)
                        .then(|| !context_removed && initial_tools.as_ref() == current.get("tools"))
                },
                workspace_context_removed: context_removed,
                token_breakdown: Some(
                    context::measure(&current, attachment_chars, 0).token_breakdown(
                        &current,
                        run.context_message.as_deref().map_or(0, js_len),
                        run.knowledge_message.as_deref().map_or(0, js_len),
                        run.memory_message.as_deref().map_or(0, js_len),
                        skill_system_chars,
                        js_len(&run.setup.system_prompt),
                        per_token,
                    ),
                ),
                // H1: each Developer-mode request's own thinking switch.
                think: if run.setup.developer {
                    current.get("think").and_then(Value::as_bool)
                } else {
                    None
                },
                think_level: current
                    .get("think")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                ..Round::default()
            };
            let mut calls: Vec<(String, Value)> = Vec::new();
            let mut workspace_attempts = Vec::new();
            energy.begin();
            let serving = run
                .setup
                .destination()
                .is_server_here()
                .then(|| self.game.serving());
            let outcome = provider.chat_stream_attempts(
                &cancel,
                &self.config,
                &mut || {
                    context_removed |= self.remove_revoked_context(&mut run, &mut current);
                    self.remove_revoked_tools(&run, &mut current);
                    let body = provider.wire_bytes(&current);
                    if !self.remote_request_allowed(&run) {
                        return Err(observatory_ollama::OllamaError::new(
                            observatory_ollama::ErrorKind::RequestRefused,
                            if run.setup.destination().is_server() {
                                "The connection to your server or its workspace access changed. Send again to use the current settings."
                            } else {
                                "The Ollama connection or workspace access changed. Send again to use the current settings."
                            },
                        ));
                    }
                    workspace_attempts.push(run.context_message.is_some());
                    Ok(body)
                },
                &mut |event| match event {
                    // One turn for the page, however many requests it takes.
                    ChatEvent::TurnStarted if round_no > 0 => {}
                    ChatEvent::TurnFinished { .. } => {}
                    ChatEvent::ToolCall { name, arguments } => {
                        energy.inferred = true;
                        calls.push((name, readable_arguments(arguments)));
                    }
                    _ => {
                        match &event {
                            ChatEvent::TextDelta { text } => {
                                energy.inferred = true;
                                content.push_str(text);
                            }
                            ChatEvent::ReasoningDelta { text } => {
                                energy.inferred = true;
                                thinking.push_str(text);
                            }
                            ChatEvent::Usage { .. } => energy.inferred = true,
                            _ => {}
                        }
                        sink(serde_json::to_value(&event).unwrap_or(Value::Null));
                    }
                },
            );
            drop(serving);
            round.tools_offered = offered_names(&current);
            if round_no > 0 && initial_tools.as_ref() != current.get("tools") {
                round.stable_prefix = run.setup.developer.then_some(false);
            }
            let round_text = js_slice(&content[round_text_from..], TOOL_ROUND_TEXT_MAX);
            // Everything this round does happens after its text.
            marks.push((lookups.len(), run.skills.records.len(), js_len(&content)));
            if with_tools || round_no > 0 {
                round.ended_at = Some((js_len(&content), js_len(&thinking)));
            }
            if run.record.workspace_context.is_some() {
                round.workspace_context_attempts = outcome
                    .sent_attempts
                    .iter()
                    .map(|&attempt| (attempt, workspace_attempts[attempt as usize - 1]))
                    .collect();
            }
            // The round describes the last body that reached the transport. Keep earlier
            // attempts' inclusion separately when a retry sent a redacted body.
            let last_included = round
                .workspace_context_attempts
                .last()
                .is_some_and(|&(_, included)| included);
            if context_removed && !last_included {
                round.workspace_context_removed = true;
                if round_no > 0 {
                    round.stable_prefix = Some(false);
                }
                round.token_breakdown = Some(
                    context::measure(&current, attachment_chars, 0).token_breakdown(
                        &current,
                        0,
                        run.knowledge_message.as_deref().map_or(0, js_len),
                        run.memory_message.as_deref().map_or(0, js_len),
                        skill_system_chars,
                        js_len(&run.setup.system_prompt),
                        per_token,
                    ),
                );
                if round_no == 0 {
                    let estimate = self.estimate_of(
                        &chat,
                        &run.history,
                        &current,
                        &active,
                        &run.setup,
                        limits,
                    );
                    run.estimated_tokens = estimate["tokens"].as_u64();
                    run.record.estimate = Some(estimate);
                }
            }
            run.skills
                .set_prompt_chars(run.prompt_chars() + replayed_chars);
            self.log_turn(
                &run.chat_id,
                &run.setup.details.name,
                round_started.elapsed().as_millis(),
                &outcome,
            );
            let delivery = outcome.delivery();
            run.record.delivery = run.record.delivery.max(delivery);
            round.delivery = Some((delivery, outcome.answered_attempts.len()));
            (round.peer_ip, round.approved_peer_ip) = run.setup.destination().take_peer();
            round.ms = millis(round_started);
            round.stats = Some(outcome.stats.clone());
            all_rounds.add_round(&outcome);
            drop(inference);
            round.finish = Some(outcome.reason);
            round.retries = outcome.retries.clone();
            // S5: the event log, and the truncation backstop on the first request.
            self.note_round(&run, &outcome);
            if round_no == 0
                && let Some(flag) = self.truncation_check(&run, &outcome)
            {
                run.record.possible_truncation = Some(flag);
            }
            if let Some(e) = &outcome.error {
                failure = overflow_detail(e).map(|detail| ("context_overflow", detail));
            }
            context_full = outcome.reason == FinishReason::MaxTokens
                && context::full_length_stop(&outcome.stats, run.setup.context_limit);
            round.context_full = context_full;
            if context_full {
                round.tool_calls = calls
                    .iter()
                    .take(MAX_TOOL_CALLS_PER_RESPONSE)
                    .map(|(name, args)| request_record::call_value(name, args))
                    .collect();
                calls.clear();
                if !context_retry_used
                    && !cancel.is_cancelled()
                    && content.len() + thinking.len() <= MAX_REPLY_BYTES
                {
                    retry_retirements = replay.retire(&mut current, extra.len());
                }
                if !retry_retirements.is_empty() {
                    context_retry_used = true;
                    round.results.push(request_record::result_value(
                        "(tool calls)", ("limit", "not run"), "not run",
                        "Context filled during generation. Retrying with older file payloads retired. Calls from the clipped reply were discarded.",
                    ));
                    content.truncate(round_text_from);
                    thinking.truncate(round_thinking_from);
                    marks.pop();
                    round.ended_at = Some((js_len(&content), js_len(&thinking)));
                    sink(json!({
                        "type": "round_rewind",
                        "textChars": js_len(&content),
                        "thinkingChars": js_len(&thinking),
                    }));
                    run.record.rounds.push(round);
                    continue;
                }
            }
            // Security review 2026-12-09: capped before anything is recorded or run.
            let steps_before_round = calls_used;
            let reserve_start = max_calls.saturating_sub(FINAL_CHECK_STEPS);
            let batch_limit = if run.setup.edits
                && calls_used < reserve_start
                && (calls.iter().any(|(name, _)| edits::is_write_tool(name))
                    || pending_final_tests(&lookups, &changed_projects, requested_test.as_ref())
                        .is_some())
            {
                reserve_start
            } else {
                max_calls
            };
            let dropped = limit_tool_calls(&mut calls, &mut calls_used, batch_limit);
            if !context_full {
                round.tool_calls = calls
                    .iter()
                    .map(|(n, a)| request_record::call_value(n, a))
                    .collect();
            } else if !round.tool_calls.is_empty() {
                round.results.push(request_record::result_value(
                    "(tool calls)", ("limit", "not run"), "not run",
                    "Context filled during generation. Calls from the clipped reply were discarded.",
                ));
            }
            if dropped > 0 {
                round.results.push(dropped_calls_result(dropped));
            }
            final_reason = outcome.reason;
            final_stats = outcome.stats.clone();
            match outcome.reason {
                FinishReason::Completed | FinishReason::MaxTokens => {
                    last_good = Some(outcome.stats.clone());
                }
                FinishReason::Cancelled => stopped = true,
                FinishReason::Failed => {
                    error = Some(failure_text(
                        outcome.error.as_ref(),
                        run.setup.context_limit,
                    ));
                }
            }
            // Security review 2026-12-09: the whole reply's text is capped too.
            if !stopped && error.is_none() && content.len() + thinking.len() > MAX_REPLY_BYTES {
                error = Some(reply_too_long());
                final_reason = FinishReason::Failed;
            }
            if stopped || error.is_some() || final_reason == FinishReason::MaxTokens {
                run.record.rounds.push(round);
                break;
            }
            if planning.is_none() && last_change == 0 && run.setup.developer && !calls.is_empty() {
                let text = content[round_text_from..].trim();
                if !text.is_empty() {
                    planning = Some(js_slice(text, 1800));
                }
            }
            if calls.is_empty()
                && !changed_projects.is_empty()
                && (!unchecked.is_empty()
                    || run.setup.agent.checks > 0 && checked_revision < last_change
                    || run.setup.agent.review && !review_done)
            {
                sink(json!({"type": "agent_phase", "phase": "verify"}));
                let mut evidence = Vec::new();
                let check_start = lookups.len();
                let pending =
                    pending_final_tests(&lookups, &changed_projects, requested_test.as_ref())
                        .is_some()
                        && run.setup.agent.checks > 0;
                let mut test_failed = self.run_fast_checks(
                    &run,
                    &code_check,
                    std::mem::take(&mut unchecked),
                    &command_limits,
                    (
                        &mut calls_used,
                        max_calls.saturating_sub(usize::from(pending)),
                    ),
                    (
                        &mut commands_used,
                        max_commands.saturating_sub(usize::from(pending)),
                    ),
                    &mut command_steps,
                    &mut verification,
                    &mut evidence,
                    &mut lookups,
                    &mut energy,
                    &cancel,
                    &mut sink,
                );
                if checked_revision < last_change && run.setup.agent.checks > 0 {
                    let workspace = self.workspace_for(&run, Capability::Execute);
                    for project in &changed_projects {
                        if !workspace.contains(project) {
                            continue;
                        }
                        let requested = requested_test
                            .as_ref()
                            .filter(|_| changed_projects.len() == 1);
                        let Some(args) = agent::test_command(project, requested) else {
                            verification.push(json!({"kind": "test", "project": project, "summary": "No supported project test entry point was found."}));
                            continue;
                        };
                        let passed = agent::test_passes(&lookups, &args);
                        let before = verification.len();
                        for _ in passed..run.setup.agent.checks {
                            if calls_used >= max_calls
                                || commands_used >= max_commands
                                || !energy.wait(&self.game, &cancel, &mut sink)
                            {
                                break;
                            }
                            let outcome = self.command_call(
                                &run,
                                (&args, &args),
                                (commands_used, max_commands),
                                &command_limits,
                                false,
                                &cancel,
                                &mut sink,
                            );
                            commands_used += 1;
                            command_steps += 1;
                            calls_used += 1;
                            verification.push(json!({"kind": "test", "project": project, "lookupId": outcome.id, "result": outcome.result, "permission": verdict_json(&outcome.verdict, &[])}));
                            evidence.push(outcome.model);
                            let succeeded =
                                outcome.lookup.as_object().is_some_and(agent::succeeded);
                            test_failed |= !succeeded && outcome.launched;
                            lookups.push(outcome.lookup);
                            if !succeeded {
                                break;
                            }
                        }
                        if before == verification.len() {
                            let short = passed < run.setup.agent.checks;
                            let summary = if short {
                                "The run reached its limit before completing the tests."
                            } else {
                                "Project tests already passed after editing."
                            };
                            verification.push(
                                json!({"kind": "test", "project": project, "summary": summary, "notRun": short}),
                            );
                        }
                    }
                    checked_revision = last_change;
                }
                whole_rewrites.scheduled_checks(&lookups[check_start..]);
                if cancel.is_cancelled() {
                    run.record.rounds.push(round);
                    stopped = true;
                    final_reason = FinishReason::Cancelled;
                    break;
                }
                let can_fix = test_failed
                    && !recovery_used
                    && calls_used < max_calls
                    && changes_used < max_changes
                    && checks.stopped.is_none()
                    && self.read_still_granted(&run);
                if can_fix {
                    recovery_used = true;
                } else if run.setup.agent.review && !review_done && self.review_allowed(&run) {
                    review_done = true;
                    if calls_used < max_calls {
                        calls_used += 1;
                        verification.push(
                            json!({"kind": "review", "summary": "Review the checkpointed diff."}),
                        );
                        evidence.push(agent::review_data(&lookups));
                    } else {
                        verification.push(json!({"kind": "review", "summary": "The run reached its limit before reviewing the diff."}));
                    }
                }
                if !evidence.is_empty() && !final_only {
                    run.record.rounds.push(round);
                    extra.push(json!({"role": "assistant", "content": round_text}));
                    let instruction = if can_fix {
                        "A project check failed. Use the remaining tools to diagnose and fix the failure if it is related to your changes. Report any remaining failures."
                    } else {
                        "Give your final answer now. Review the verification evidence and report failures and refusals."
                    };
                    extra.push(json!({"role": "user", "content": format!("[Observatory] {instruction} {}", agent::data(&evidence.join("\n")))}));
                    final_only = !can_fix;
                    let skill_tool = initial_tools.as_ref().is_some_and(has_skill_tool);
                    match self.make_request(
                        &run,
                        &extra,
                        run.setup.developer,
                        skill_tool,
                        round_no + 1,
                    ) {
                        Ok(mut next) => {
                            if run.setup.details.thinking {
                                let recovery_thinking = can_fix && !recovered_with_thinking;
                                recovered_with_thinking |= recovery_thinking;
                                next["think"] = thinking_value(
                                    &run.setup,
                                    round_no + 1,
                                    recovery_thinking,
                                    !can_fix,
                                );
                            }
                            run.record.note_tools(&next);
                            current = next;
                            if !content.is_empty() && !content.ends_with('\n') {
                                content.push_str("\n\n");
                                sink(json!({"type": "text_delta", "text": "\n\n"}));
                            }
                            continue;
                        }
                        Err(e) => {
                            error = Some(e);
                            final_reason = FinishReason::Failed;
                            break;
                        }
                    }
                }
            }
            // H2: rounds spent on changes count as the changes made, so a reply that only
            // reads ends exactly as before.
            if !with_tools || calls.is_empty() || final_only || round_no > max_calls + 3 {
                // Calls that are never answered (final-only round or the round limit) are
                // still decided and recorded: the audit trail has one decision per call.
                for (name, args) in &calls {
                    let args = parse_arguments(args.clone());
                    let limits = limits_json(
                        lookups.len() - changes_used - command_steps,
                        max_lookups,
                        calls_used,
                        max_calls,
                    );
                    let mut verdict =
                        self.decide(&run, name, &args, false, 0, max_lookups, false, &[]);
                    if final_only {
                        verdict.rule = "limit";
                        verdict.reason = FINAL_ANSWER.to_owned();
                        round.results.push(request_record::result_value(
                            name,
                            ("limit", "not run"),
                            "not run",
                            FINAL_ANSWER,
                        ));
                    }
                    self.note_decision(
                        &mut round,
                        &run.chat_id,
                        name,
                        None,
                        &verdict,
                        None,
                        &limits,
                        false,
                    );
                }
                run.record.rounds.push(round);
                break;
            }

            if round_no == 0 && run.setup.developer {
                sink(json!({"type": "agent_phase", "phase": "act"}));
            }
            let offered = round.tools_offered.clone();
            // H1: in Developer mode each call is checked against the offered tool's schema
            // before anything is decided or run (a correction instead of a silent refusal).
            let offered_defs: Vec<Value> = current
                .get("tools")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            // Corrections for tools that don't exist go back as one note after this round's
            // tool results (a tool message may only name a tool that exists).
            let mut notes: Vec<String> = Vec::new();
            let mut last_tool_message: Option<usize> = None;
            // Only tools offered in THIS request are answered; anything else is refused.
            let known: Vec<&(String, Value)> = calls
                .iter()
                .filter(|(name, _)| offered.contains(name))
                .collect();
            let assistant_message = extra.len();
            if !known.is_empty() {
                extra.push(json!({
                    "role": "assistant",
                    "content": round_text,
                    "tool_calls": known.iter().map(|(name, args)| json!({ "function": { "name": name, "arguments": parse_arguments(args.clone()) } })).collect::<Vec<_>>(),
                }));
            }
            let known_count = known.len();
            let skill_offered = offered.iter().any(|n| n == LOAD_SKILL);
            let changes_were_open = changes_used < max_changes;
            let mut next_call_index = 0;
            for (index, (name, raw)) in calls.iter().enumerate() {
                let call_index = offered.contains(name).then(|| {
                    let index = next_call_index;
                    next_call_index += 1;
                    index
                });
                let original = parse_arguments(raw.clone());
                if !energy.wait(&self.game, &cancel, &mut sink) {
                    stopped = true;
                    break;
                }
                let limits = limits_json(
                    lookups.len() - changes_used - command_steps,
                    max_lookups,
                    calls_used,
                    max_calls,
                );
                let workspace = if name == commands::NAME
                    || run.setup.developer && offered.contains(name) && path_target(name).is_some()
                {
                    crate::permissions::model::classify(name).map_or_else(Vec::new, |class| {
                        match class {
                            crate::permissions::model::ToolClass::Needs(capability) => {
                                self.workspace_for(&run, capability)
                            }
                            crate::permissions::model::ToolClass::Skill
                            | crate::permissions::model::ToolClass::Remember
                            | crate::permissions::model::ToolClass::Mcp => Vec::new(),
                        }
                    })
                } else {
                    Vec::new()
                };
                let pre = run
                    .tool_loop()
                    .then(|| checks.pre(name, raw, &offered, &offered_defs, &workspace));
                // A checked call runs with its arguments as checked ("40" read as 40).
                // A preflight fix runs the corrected arguments and keeps the model's original.
                let (args, original): (&Value, &Value) = match &pre {
                    Some(Pre::Normal(a)) => (a, a),
                    Some(Pre::Preflight { args, original, .. }) => (args, original),
                    Some(Pre::Repeat { args, .. }) => (args, args),
                    _ => (&original, &original),
                };
                let correction = match &pre {
                    Some(Pre::Preflight { path, .. } | Pre::Repeat { path, .. }) => path.as_ref(),
                    _ => None,
                };
                if name == LOAD_SKILL {
                    // Decided by the engine too (a skill is text: allowed when offered).
                    let verdict = self.decide(&run, name, args, skill_offered, 0, 1, false, &[]);
                    self.note_decision(
                        &mut round,
                        &run.chat_id,
                        name,
                        None,
                        &verdict,
                        None,
                        &limits,
                        false,
                    );
                    // Never a file read: a name from the list in, that skill's text out.
                    let allowed = verdict.decision == Decision::Allow;
                    let answer = if allowed {
                        run.skills.load_by_tool(args)
                    } else {
                        run.skills.refuse_tool(args, SKILL_NOT_OFFERED)
                    };
                    sink(json!({ "type": "skill", "skill": record_json(&answer.record) }));
                    let skill_name = answer
                        .record
                        .get("name")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("?")
                        .to_owned();
                    let status = answer
                        .record
                        .get("status")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("refused")
                        .to_owned();
                    round.results.push(request_record::result_value(
                        LOAD_SKILL,
                        ("skill", &skill_name),
                        &status,
                        &answer.output,
                    ));
                    if skill_offered {
                        extra.push(json!({ "role": "tool", "tool_name": LOAD_SKILL, "content": answer.output }));
                    }
                    continue;
                }
                // S2b: decided now, from the settings as they are now, right before it would run:
                // a profile or folder change made while the reply runs applies to this call.
                let is_change = edits::is_write_tool(name);
                let steps_left = max_calls.saturating_sub(steps_before_round + index);
                // The reserve holds only while changes wait for a full requested-test run. A
                // full run on the latest revision lifts it, and the next change brings it back.
                let in_reserve = steps_left <= FINAL_CHECK_STEPS
                    && last_change > 0
                    && pending_final_tests(&lookups, &changed_projects, requested_test.as_ref())
                        .is_some();
                let mut verdict = if name == commands::NAME {
                    self.decide(
                        &run,
                        name,
                        args,
                        offered.contains(name) || max_commands > 0 && commands_used >= max_commands,
                        commands_used,
                        max_commands,
                        false,
                        &[],
                    )
                } else if is_change {
                    self.decide(
                        &run,
                        name,
                        args,
                        offered.contains(name) || max_changes > 0 && changes_used >= max_changes,
                        changes_used,
                        max_changes,
                        false,
                        &task_folders,
                    )
                } else {
                    self.decide(
                        &run,
                        name,
                        args,
                        offered.contains(name),
                        lookups.len() - changes_used - command_steps,
                        max_lookups,
                        false,
                        &[],
                    )
                };
                if let Some(correction) = correction {
                    correction.keep_scope(&mut verdict);
                }
                if let Some(Pre::RefusedPath(reason)) = &pre
                    && (verdict.decision != Decision::Deny || verdict.rule == "outsideWorkspace")
                {
                    verdict.decision = Decision::Deny;
                    verdict.rule = "outsideWorkspace";
                    verdict.reason = reason.clone();
                }
                if verdict.rule == "outsideWorkspace" && path_target(name).is_some() {
                    verdict.reason.push(' ');
                    verdict.reason.push_str(policy::WORKSPACE_ROOT_HINT);
                }
                if !run.tool_loop() {
                    // No file tools were offered in this reply: chat mode never runs a file tool,
                    // whatever the model asks for (and the model is not answered).
                    self.note_decision(
                        &mut round,
                        &run.chat_id,
                        name,
                        None,
                        &verdict,
                        None,
                        &limits,
                        false,
                    );
                    continue;
                }
                let reserved = if in_reserve && name != commands::NAME && !is_change {
                    Some("The remaining steps are for tests and focused repairs. Use the file contents already returned.".to_owned())
                } else if name == commands::NAME && run.setup.edits && commands_used < max_commands
                {
                    let left = max_commands - commands_used;
                    // Slots are held back only for a test that is due: files changed since the
                    // last full requested-test run, or a test the user asked for that hasn't run.
                    let protect = left <= FINAL_CHECK_COMMANDS
                        && if last_change > 0 {
                            pending_final_tests(
                                &lookups,
                                &changed_projects,
                                requested_test.as_ref(),
                            )
                            .is_some()
                        } else {
                            max_commands > 1
                                && requested_test.as_ref().is_some_and(|requested| {
                                    workspace.iter().any(|root| {
                                        agent::test_command(root, Some(requested)).is_some_and(
                                            |test| !agent::ran_requested_test(&lookups, &test),
                                        )
                                    })
                                })
                        };
                    reserved_command_note(in_reserve, left, protect, args)
                } else {
                    None
                };
                if reserved.is_some()
                    || verdict.rule == "limit" && (name == commands::NAME || is_change)
                {
                    let text = if let Some(note) = reserved {
                        verdict.decision = Decision::Deny;
                        verdict.rule = "finalCheckReserve";
                        verdict.reason = note.clone();
                        checks.seen.remove(&lookup_call_key(&workspace, name, args));
                        note
                    } else if name == commands::NAME {
                        toolcheck::budget_closed_text("commands", max_commands)
                    } else {
                        toolcheck::budget_closed_text("changes", max_changes)
                    };
                    self.note_decision(
                        &mut round,
                        &run.chat_id,
                        name,
                        None,
                        &verdict,
                        None,
                        &limits,
                        false,
                    );
                    round.results.push(request_record::result_value(
                        name,
                        ("limit", "not run"),
                        "not run",
                        &text,
                    ));
                    if offered.contains(name) {
                        extra.push(json!({ "role": "tool", "tool_name": name, "content": text }));
                        last_tool_message = Some(extra.len() - 1);
                    } else {
                        notes.push(text);
                    }
                    continue;
                }
                // H1: a call that doesn't fit (or repeats one already made) is not run and gets
                // one short correction, unless the engine refused it for its own reason (that
                // refusal is what the model must hear).
                let fix = match &pre {
                    Some(Pre::Correct { kind, text }) => Some((false, *kind, text.clone())),
                    Some(Pre::Repeat { .. }) => {
                        Some((true, "repeat", toolcheck::repeat_text(name)))
                    }
                    _ => None,
                };
                if let Some((repeat, kind, text)) = fix
                    && (verdict.decision != Decision::Deny
                        || verdict.rule == "unknownTool"
                        || (name == commands::NAME
                            && !repeat
                            && verdict.rule == "outsideWorkspace"))
                {
                    let text = toolcheck::bounded(match correction {
                        Some(correction) => correction.annotate(name, false, text),
                        None => text,
                    });
                    let not_run = Verdict {
                        decision: Decision::Deny,
                        rule: if repeat { "repeat" } else { "invalidCall" },
                        reason: if repeat {
                            "the same call was already made in this reply, so it was not run again"
                                .to_owned()
                        } else {
                            "the call did not fit the tool's description, so it was not run; the \
                             model was told how to fix it"
                                .to_owned()
                        },
                        ..verdict
                    };
                    self.note_decision(
                        &mut round,
                        &run.chat_id,
                        name,
                        None,
                        &not_run,
                        None,
                        &limits,
                        false,
                    );
                    round.results.push(request_record::result_value(
                        name,
                        ("check", kind),
                        if repeat { "repeat" } else { "corrected" },
                        &text,
                    ));
                    checks.corrections.push(json!({
                        "round": round_no,
                        "tool": js_slice(name, 64),
                        "kind": kind,
                        "text": text,
                    }));
                    if offered.contains(name) {
                        extra.push(json!({ "role": "tool", "tool_name": name, "content": text }));
                        last_tool_message = Some(extra.len() - 1);
                    } else {
                        notes.push(text);
                    }
                    continue;
                }
                if name == REMEMBER_TOOL {
                    // H7: a note for the project's memory. It always waits for my answer.
                    let outcome = self.remember_call(
                        &run,
                        &chat,
                        args,
                        offered.contains(name),
                        proposals_used,
                        &lookups,
                        &cancel,
                        &mut sink,
                    );
                    proposals_used += usize::from(outcome.asked);
                    self.note_decision(
                        &mut round,
                        &run.chat_id,
                        name,
                        Some(&outcome.id),
                        &outcome.verdict,
                        outcome.answer,
                        &limits,
                        false,
                    );
                    round.results.push(outcome.result);
                    lookups.push(JsonValue::Object(outcome.lookup));
                    if offered.contains(name) {
                        extra.push(
                            json!({ "role": "tool", "tool_name": name, "content": outcome.model }),
                        );
                        last_tool_message = Some(extra.len() - 1);
                    } else {
                        notes.push(outcome.model);
                    }
                    if cancel.is_cancelled() {
                        stopped = true;
                        break;
                    }
                    continue;
                }
                if let Some(tool) = run.setup.plugin_tool(name).cloned() {
                    // D20: a plug-in's tool. Refused (and counted) unless this request offered
                    // it and the reply has steps left; otherwise asked about and run.
                    if matches!(verdict.rule, "notOffered" | "limit") {
                        let text = if verdict.rule == "limit" {
                            format!(
                                "Lookup limit reached ({} per reply). Answer now with what you have.",
                                run.setup.max_lookups
                            )
                        } else {
                            format!(
                                "Refused: {name} was switched off, so it was not run. Answer with what you have."
                            )
                        };
                        self.note_decision(
                            &mut round,
                            &run.chat_id,
                            name,
                            None,
                            &verdict,
                            None,
                            &limits,
                            false,
                        );
                        round.results.push(request_record::result_value(
                            name,
                            ("limit", "not run"),
                            "not run",
                            &text,
                        ));
                        if offered.contains(name) {
                            extra.push(
                                json!({ "role": "tool", "tool_name": name, "content": text }),
                            );
                            last_tool_message = Some(extra.len() - 1);
                        } else {
                            notes.push(text);
                        }
                        continue;
                    }
                    let outcome = self.plugin_call(
                        &run,
                        &tool,
                        args,
                        (lookups.len() - changes_used - command_steps, max_lookups),
                        &cancel,
                        &mut sink,
                    );
                    self.note_decision(
                        &mut round,
                        &run.chat_id,
                        name,
                        Some(&outcome.id),
                        &outcome.verdict,
                        outcome.answer,
                        &limits,
                        outcome.timed_out,
                    );
                    if outcome.outside
                        && run.outside.as_ref().is_none_or(|o| o.how == Came::Offered)
                    {
                        run.outside = Some(Outside {
                            name: tool.server_name.clone(),
                            how: Came::Result,
                        });
                    }
                    if outcome.ran && tool.kind != crate::mcp::config::Kind::Read {
                        // It may have changed files: looking again is not a repeat.
                        checks.forget_calls();
                    }
                    round.results.push(outcome.result);
                    lookups.push(JsonValue::Object(outcome.lookup));
                    extra.push(
                        json!({ "role": "tool", "tool_name": name, "content": agent::data(&outcome.model) }),
                    );
                    last_tool_message = Some(extra.len() - 1);
                    if cancel.is_cancelled() {
                        stopped = true;
                        break;
                    }
                    continue;
                }
                if name == commands::NAME && offered.contains(name) {
                    let source = agent::source(name, args, &lookups, &run.sent_texts());
                    let mut outcome = self.command_call(
                        &run,
                        (args, original),
                        (commands_used, max_commands),
                        &command_limits,
                        run.setup.permission_mode == crate::permissions::mode::Mode::Plan,
                        &cancel,
                        &mut sink,
                    );
                    commands_used = (commands_used + 1).min(max_commands);
                    command_steps += 1;
                    self.note_decision(
                        &mut round,
                        &run.chat_id,
                        name,
                        Some(&outcome.id),
                        &outcome.verdict,
                        outcome.answer,
                        &limits,
                        false,
                    );
                    if outcome.launched {
                        checks.forget_file_calls();
                        if agent::is_test(args) || agent::is_check(args) {
                            whole_rewrites.checked();
                        }
                    }
                    if let Some(source) = source {
                        if let JsonValue::Object(step) = &mut outcome.lookup {
                            step.insert("suggestedBy", source.as_str());
                        }
                        provenance.push(json!({"lookupId": outcome.id, "suggestedBy": source}));
                    }
                    round.results.push(outcome.result);
                    lookups.push(outcome.lookup);
                    extra.push(
                        json!({ "role": "tool", "tool_name": name, "content": agent::data(&outcome.model) }),
                    );
                    last_tool_message = Some(extra.len() - 1);
                    if cancel.is_cancelled() {
                        stopped = true;
                        break;
                    }
                    continue;
                }
                if is_change && run.setup.edits && offered.contains(name) {
                    // H2: a change: decided, planned, asked about, made with its checkpoint.
                    let source = agent::source(name, args, &lookups, &run.sent_texts());
                    let mut whole_path = None;
                    let outcome = self.change_call(
                        &run,
                        name,
                        (args, correction),
                        true,
                        verdict,
                        (changes_used, max_changes),
                        &mut task_folders,
                        |plan| {
                            if !plan.whole_file {
                                return None;
                            }
                            if in_reserve {
                                return Some((
                                    "finalCheckReserve",
                                    "The remaining steps are for tests and focused repairs. Run the tests or use a smaller edit.".into(),
                                ));
                            }
                            let key = crate::dev::policy::key(std::path::Path::new(&plan.path));
                            if whole_rewrites.hold(&key) {
                                return Some((
                                    "wholeFileRewrite",
                                    format!("You already rewrote {} without testing. Run the tests or make a focused edit. Repeat this call if the full replacement is needed.", plan.path),
                                ));
                            }
                            whole_path = Some(key);
                            None
                        },
                        &cancel,
                        &mut sink,
                    );
                    let mut outcome = match outcome {
                        Ok(outcome) => outcome,
                        Err((verdict, text)) => {
                            checks.seen.remove(&toolcheck::call_key(name, args));
                            self.note_decision(
                                &mut round,
                                &run.chat_id,
                                name,
                                None,
                                &verdict,
                                None,
                                &limits,
                                false,
                            );
                            round.results.push(request_record::result_value(
                                name,
                                ("check", verdict.rule),
                                "not run",
                                &text,
                            ));
                            extra.push(json!({"role": "tool", "tool_name": name, "content": text}));
                            last_tool_message = Some(extra.len() - 1);
                            continue;
                        }
                    };
                    changes_used += 1;
                    self.note_decision(
                        &mut round,
                        &run.chat_id,
                        name,
                        Some(&outcome.id),
                        &outcome.verdict,
                        outcome.answer,
                        &limits,
                        false,
                    );
                    if outcome.changed {
                        if let Some(path) = whole_path {
                            whole_rewrites.applied(path);
                        }
                        let paths = ["path", "to"]
                            .into_iter()
                            .filter_map(|key| outcome.result["change"][key].as_str())
                            .collect::<Vec<_>>();
                        if matches!(name.as_str(), "write_file" | "edit_file")
                            && agent::succeeded(&outcome.lookup)
                            && let (Some(call), Some(path)) = (call_index, paths.first())
                        {
                            replay.remember(path, extra.len(), assistant_message, Some(call));
                            // Only a whole-file write leaves a full copy behind. A small edit
                            // must not retire the file text the model already read.
                            if name == "write_file" {
                                replay.full_copy(path, extra.len());
                            }
                        }
                        self.workspace_context.invalidate(&paths);
                        if run.setup.agent.level != Effort::Low
                            && !matches!(code_check, code_checks::Setting::Off)
                            && name != "create_folder"
                        {
                            unchecked.extend(paths.into_iter().map(std::path::PathBuf::from));
                        }
                        last_change = lookups.len() + 1;
                        for root in &outcome.verdict.scope {
                            changed_projects.insert(root.clone());
                        }
                        // Reading a changed file again is not a repeat.
                        checks.forget_calls();
                    }
                    if let Some(source) = source {
                        outcome.lookup.insert("suggestedBy", source.as_str());
                        provenance.push(json!({"lookupId": outcome.id, "suggestedBy": source}));
                    }
                    round.results.push(outcome.result);
                    lookups.push(JsonValue::Object(outcome.lookup));
                    extra.push(
                        json!({ "role": "tool", "tool_name": name, "content": agent::data(&outcome.output) }),
                    );
                    last_tool_message = Some(extra.len() - 1);
                    if cancel.is_cancelled() {
                        stopped = true;
                        break;
                    }
                    continue;
                }
                let id = new_message_id();
                let is_tool = dev_tools::TOOL_NAMES.contains(&name.as_str());
                let is_known = is_tool && offered.contains(name);
                let mut answer: Option<&'static str> = None;
                let mut asked_refusal: Option<ask::Refusal> = None;
                if verdict.decision == Decision::Ask {
                    // "Ask before each lookup" (or a saved ask rule): the card, with scopes.
                    let scope = ask::AskScope {
                        profile: verdict.profile.id().to_owned(),
                        capability: verdict.capability.map_or("", |c| c.id()).to_owned(),
                        folders: verdict.scope.clone(),
                        rule: verdict.rule.to_owned(),
                        remote_origin: run
                            .setup
                            .destination()
                            .remote
                            .then(|| run.setup.destination().origin.clone()),
                        ..ask::AskScope::default()
                    };
                    let still_allowed = || {
                        let mut fresh =
                            self.decide(&run, name, args, true, 0, usize::MAX, false, &[]);
                        if let Some(correction) = correction {
                            correction.keep_scope(&mut fresh);
                        }
                        fresh.decision != Decision::Deny
                    };
                    match self.ask_lookup(
                        &run.chat_id,
                        &id,
                        name,
                        args,
                        &scope,
                        None,
                        &cancel,
                        &mut sink,
                        &still_allowed,
                    ) {
                        Ok(given) => {
                            answer = Some(given.id());
                            // Decided again after the wait: a revocation meanwhile still wins.
                            let mut again = self.decide(
                                &run,
                                name,
                                args,
                                offered.contains(name),
                                lookups.len() - changes_used - command_steps,
                                max_lookups,
                                false,
                                &[],
                            );
                            if let Some(correction) = correction {
                                correction.keep_scope(&mut again);
                            }
                            verdict = if again.decision == Decision::Deny {
                                again
                            } else {
                                Verdict {
                                    decision: Decision::Allow,
                                    reason: format!("you chose Allow ({})", given.id()),
                                    ..verdict
                                }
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
                            verdict = Verdict {
                                decision: Decision::Deny,
                                reason: refusal.summary.to_owned(),
                                ..verdict
                            };
                            asked_refusal = Some(refusal);
                        }
                    }
                }
                let mut timed_out = false;
                let output = if let Some(refusal) = asked_refusal {
                    // "Ask before each lookup": not allowed, no answer in time, or stopped.
                    let mut lookup = ask::refused_lookup(&id, name, args, &refusal);
                    let output = if let Some(correction) = correction {
                        let output = correction.annotate(name, false, refusal.output.to_owned());
                        lookup.insert("output", output.as_str());
                        output
                    } else {
                        refusal.output.to_owned()
                    };
                    lookup.insert("permission", JsonValue::from(verdict_json(&verdict, &[])));
                    sink(json!({ "type": "lookup", "lookup": record_json(&lookup) }));
                    round.results.push(request_record::result_value(
                        name,
                        ("lookupId", &id),
                        "refused",
                        &output,
                    ));
                    lookups.push(JsonValue::Object(lookup));
                    output
                } else if matches!(verdict.rule, "notOffered" | "limit") {
                    // Over the limit, or not offered in this request: never run.
                    let text = format!(
                        "Lookup limit reached ({} per reply). Answer now with what you have.",
                        run.setup.max_lookups
                    );
                    round.results.push(request_record::result_value(
                        name,
                        ("limit", "not run"),
                        "not run",
                        &text,
                    ));
                    text
                } else {
                    let result = if verdict.decision == Decision::Allow {
                        let running_folders = verdict.scope.clone();
                        if is_known {
                            let mut running = JsonObject::new();
                            running.insert("id", id.as_str());
                            running.insert("tool", name.as_str());
                            running.insert("args", JsonValue::from(args.clone()));
                            running.insert("status", "running");
                            sink(json!({ "type": "lookup", "lookup": record_json(&running) }));
                        }
                        // Only the workspace folders the engine just checked, never the turn's
                        // snapshot. S9: on Linux names keep their case (`/a/Proj` is not
                        // `/a/proj`), so only the exact folder the engine checked counts.
                        let workspace = self.workspace_for(&run, Capability::Read);
                        let same = |r: &String, f: &String| {
                            if cfg!(windows) {
                                r.eq_ignore_ascii_case(f)
                            } else {
                                r == f
                            }
                        };
                        let folders: Vec<String> = workspace
                            .into_iter()
                            .filter(|f| running_folders.iter().any(|r| same(r, f)))
                            .collect();
                        let (result, late) =
                            run_tool_with_timeout(&folders, name, args, &cancel, TOOL_TIMEOUT);
                        timed_out = late;
                        result
                    } else if verdict.rule == "unknownTool" {
                        // Unknown names come back refused (nothing is opened).
                        dev_tools::run_tool_cancellable(&[], name, args, &cancel)
                    } else if verdict.rule == "outsideWorkspace" {
                        dev_tools::refusal_result(name, args, &verdict.reason)
                    } else {
                        dev_tools::refusal_result(
                            name,
                            args,
                            &format!(
                                "Refused: {}, so it was not run. Answer with what you have.",
                                verdict.reason
                            ),
                        )
                    };
                    let mut output = result
                        .get("output")
                        .and_then(JsonValue::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    if timed_out {
                        output = format!(
                            "Stopped: the lookup took longer than {} seconds. {output}",
                            TOOL_TIMEOUT.as_secs()
                        );
                    }
                    let ok = result.get("ok").and_then(JsonValue::as_bool) == Some(true);
                    let full_read = name == "read_file" && ok && context::is_full_read(&output);
                    if let Some(correction) = correction {
                        output = correction.annotate(name, ok && !timed_out, output);
                    }
                    let mut lookup = JsonObject::new();
                    lookup.insert("id", id.as_str());
                    for (k, v) in result.iter() {
                        if k == "output" {
                            lookup.insert("output", js_slice(&output, LOOKUP_OUTPUT_MAX));
                        } else {
                            lookup.insert(k, v.clone());
                        }
                    }
                    lookup.insert("status", "done");
                    lookup.insert("permission", JsonValue::from(verdict_json(&verdict, &[])));
                    sink(json!({ "type": "lookup", "lookup": record_json(&lookup) }));
                    if is_known
                        && name == "read_file"
                        && ok
                        && !timed_out
                        && let Some(path) = result.get("path").and_then(JsonValue::as_str)
                    {
                        replay.remember(path, extra.len(), extra.len(), None);
                        if full_read {
                            replay.full_copy(path, extra.len());
                        }
                    }
                    round.results.push(request_record::result_value(
                        name,
                        ("lookupId", &id),
                        if ok { "done" } else { "refused" },
                        &output,
                    ));
                    lookups.push(JsonValue::Object(lookup));
                    output
                };
                self.note_decision(
                    &mut round,
                    &run.chat_id,
                    name,
                    Some(&id),
                    &verdict,
                    answer,
                    &limits,
                    timed_out,
                );
                if cancel.is_cancelled() {
                    stopped = true;
                    break;
                }
                if is_known {
                    extra.push(json!({ "role": "tool", "tool_name": name, "content": agent::data(&output) }));
                    last_tool_message = Some(extra.len() - 1);
                }
            }
            if run.setup.agent.level == Effort::High
                && !unchecked.is_empty()
                && !stopped
                && calls_used < max_calls.saturating_sub(FINAL_CHECK_STEPS)
                && commands_used < max_commands.saturating_sub(FINAL_CHECK_COMMANDS)
            {
                sink(json!({"type": "agent_phase", "phase": "verify"}));
                let mut evidence = Vec::new();
                let check_start = lookups.len();
                self.run_fast_checks(
                    &run,
                    &code_check,
                    std::mem::take(&mut unchecked),
                    &command_limits,
                    (&mut calls_used, max_calls.saturating_sub(FINAL_CHECK_STEPS)),
                    (
                        &mut commands_used,
                        max_commands.saturating_sub(FINAL_CHECK_COMMANDS),
                    ),
                    &mut command_steps,
                    &mut verification,
                    &mut evidence,
                    &mut lookups,
                    &mut energy,
                    &cancel,
                    &mut sink,
                );
                whole_rewrites.scheduled_checks(&lookups[check_start..]);
                if !evidence.is_empty() {
                    extra.push(json!({"role": "user", "content": format!(
                        "[Observatory] Fast checks after this edit batch. Fix diagnostics related to your changes and report anything unresolved. {}",
                        agent::data(&evidence.join("\n"))
                    )}));
                }
            }
            // H1: whether the model still wants to look (it called a tool it was offered, or it
            // was corrected), and if lookups stop now, why; else a reminder when few are left.
            let wants_more = known_count > 0 || !notes.is_empty() || checks.over_cap;
            let steps_left = max_calls.saturating_sub(calls_used);
            if (1..=FINAL_CHECK_STEPS).contains(&steps_left)
                && last_change > reserve_revision
                && let Some(tests) =
                    pending_final_tests(&lookups, &changed_projects, requested_test.as_ref())
            {
                reserve_revision = last_change;
                notes.push(final_check_note(steps_left, &tests));
            }
            let repeat_limit = checks.repeats >= toolcheck::MAX_REPEATS;
            let mut budget_notes = Vec::new();
            if run.tool_loop()
                && (wants_more || repeat_limit)
                && !stopped
                && checks.stopped.is_none()
            {
                let reads_left = lookups.len() - changes_used - command_steps < max_lookups;
                let changes_left = changes_used < max_changes;
                let commands_left = commands_used < max_commands;
                let budget_used = !reads_left
                    && !changes_left
                    && !commands_left
                    && offered.iter().any(|o| {
                        dev_tools::TOOL_NAMES.contains(&o.as_str())
                            || edits::is_write_tool(o)
                            || o == commands::NAME
                            || run.setup.plugin_tool(o).is_some()
                    });
                checks.stopped = if repeat_limit {
                    Some(StopReason::Repeats)
                } else if checks.over_cap {
                    Some(StopReason::Corrections)
                } else if budget_used {
                    Some(StopReason::Budget)
                } else {
                    None
                };
                if checks.stopped != Some(StopReason::Budget) {
                    if reads_open && !reads_left {
                        budget_notes.push(toolcheck::reads_closed_text(max_lookups));
                    }
                    if changes_were_open && !changes_left {
                        budget_notes.push(toolcheck::budget_closed_text("changes", max_changes));
                    }
                    if max_commands > 0 && commands_open && !commands_left {
                        budget_notes.push(toolcheck::budget_closed_text("commands", max_commands));
                    }
                }
                reads_open = reads_left;
                commands_open = commands_left;
                if let Some(reason) = checks.stopped {
                    budget_notes.push(toolcheck::stop_text(
                        reason,
                        &[
                            ("lookups", max_lookups),
                            ("changes", max_changes),
                            ("commands", max_commands),
                        ],
                    ));
                } else if reads_left
                    && let Some(note) = toolcheck::nearly_text(
                        (max_lookups - (lookups.len() - changes_used - command_steps)) as u64,
                    )
                {
                    budget_notes.push(note);
                }
            }
            if !budget_notes.is_empty() {
                let note = budget_notes.join("\n");
                match last_tool_message {
                    Some(i) => {
                        let before = extra[i]["content"].as_str().unwrap_or_default().to_owned();
                        extra[i]["content"] = Value::from(format!("{before}\n\n{note}"));
                    }
                    None => notes.push(note),
                }
            }
            if !notes.is_empty() {
                if known_count == 0 {
                    // Keeps the turns in order: the model's own words this round, then the note.
                    extra.push(json!({ "role": "assistant", "content": round_text }));
                }
                extra.push(json!({
                    "role": "user",
                    "content": format!("[Observatory] {}", notes.join("\n")),
                }));
            }
            run.record.rounds.push(round);
            if stopped || cancel.is_cancelled() {
                stopped = true;
                final_reason = FinishReason::Cancelled;
                final_stats = TurnStats::default();
                break;
            }
            // Tool results count against the skills budget for any further load.
            run.skills.set_prompt_chars(
                run.prompt_chars() + chars_of_extra(&extra).saturating_sub(retired_chars),
            );
            let dev_next = run.setup.developer
                && wants_more
                && checks.stopped.is_none()
                && (run.setup.reads && lookups.len() - changes_used - command_steps < max_lookups
                    || changes_used < max_changes
                    || commands_used < max_commands)
                && if run.setup.destination().remote {
                    self.remote_request_allowed(&run)
                } else {
                    self.read_still_granted(&run)
                };
            let skill_tool = initial_tools.as_ref().is_some_and(has_skill_tool);
            let skill_next = !run.setup.developer
                && skill_tool
                && known_count > 0
                && run.skills.can_offer_tool();
            let plugin_next = wants_more
                && checks.stopped.is_none()
                && lookups.len() - changes_used - command_steps < max_lookups
                && self.plugins_still_on(&run);
            final_only = calls_used >= max_calls || !(dev_next || skill_next || plugin_next);
            if final_only {
                extra.push(
                    json!({"role": "user", "content": format!("[Observatory] {FINAL_ANSWER}")}),
                );
            }
            match self.make_request(&run, &extra, run.setup.developer, skill_tool, round_no + 1) {
                Ok(mut next) => {
                    if run.setup.developer && run.setup.details.thinking {
                        let failed =
                            !recovered_with_thinking
                                && lookups.last().and_then(JsonValue::as_object).is_some_and(
                                    |step| step.get("command").is_some() && !agent::succeeded(step),
                                );
                        recovered_with_thinking |= failed;
                        next["think"] = thinking_value(&run.setup, round_no + 1, failed, false);
                    }
                    run.record.note_tools(&next);
                    current = next;
                }
                Err(e) => {
                    error = Some(e);
                    final_reason = FinishReason::Failed;
                    break;
                }
            }
            if !content.is_empty() && !content.ends_with('\n') {
                content.push_str("\n\n");
                sink(json!({ "type": "text_delta", "text": "\n\n" }));
            }
        }
        // H3: one evidence record gives the status, the line under the reply and the chat warning.
        let test_evidence =
            (run.setup.edits && (last_change > 0 || agent::attempted_test(&lookups))).then(|| {
                let evidence = agent::Evidence::new(&lookups);
                // A requested check counts in a changed project, else in the chat's one folder.
                let folder = match run.workspace_folders.as_slice() {
                    [only] if changed_projects.is_empty() => Some(only),
                    _ => None,
                };
                let requested: Vec<Value> = requested_tests
                    .iter()
                    .map(|test| agent::test_command(folder?, Some(test)))
                    .collect::<Option<_>>()
                    .unwrap_or_else(|| requested_tests.clone());
                let verdict = evidence.verdict(&changed_projects, &requested);
                (evidence.json(&verdict), verdict)
            });
        let test_status = test_evidence.as_ref().map(|(_, verdict)| verdict.status);
        let out_of_steps = calls_used >= max_calls || checks.stopped == Some(StopReason::Budget);
        let status_line = test_evidence
            .as_ref()
            .and_then(|(_, verdict)| verdict.note(last_change > 0, changed_projects.len() > 1));
        if let Some(note) = &status_line {
            let separator = if content.is_empty() || content.ends_with("\n\n") {
                ""
            } else if content.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            let text = format!("{separator}{note}");
            content.push_str(&text);
            sink(json!({"type": "text_delta", "text": text}));
        }
        let mut finished = serde_json::to_value(ChatEvent::TurnFinished {
            reason: final_reason,
            stats: final_stats,
        })
        .unwrap_or(Value::Null);
        if context_full && final_reason == FinishReason::MaxTokens {
            finished["reason"] = json!("context_full");
        }
        sink(finished);
        run.record.total_ms = millis(started);
        all_rounds.elapsed_ms = Some(run.record.total_ms);
        if let Some(record) = &mut run.record.workspace_context
            && record.get("message").is_some()
            && !run.record.rounds.iter().any(|round| {
                round
                    .workspace_context_attempts
                    .iter()
                    .any(|&(_, included)| included)
            })
        {
            let note = if context_removed {
                "Workspace context was omitted after Read access was revoked."
            } else {
                "Workspace context was not sent."
            };
            *record = json!({"budget": record["budget"], "note": note});
        }
        Self::settle_knowledge(&mut run);
        self.settle_memory(&mut run);
        let watt_hours = energy.finish();
        let rate = crate::settings::service::energy_cost(&run.setup.settings);
        run.record.energy = Some(json!({
            "wattHours": watt_hours,
            "cost": watt_hours.zip(rate).map(|(wh, per_kwh)| wh / 1000.0 * per_kwh),
        }));
        run.record.extra = extra;
        // H1 (S6/D19 transparency): every correction sent, the repeats, and why lookups stopped.
        if let Some(Value::Object(o)) = run.record.tools.as_mut() {
            o.insert(
                "lookupsUsed".into(),
                Value::from(lookups.len() - changes_used - command_steps),
            );
            if run.setup.edits {
                o.insert("changesUsed".into(), Value::from(changes_used));
                o.insert("changesMax".into(), Value::from(max_changes));
                o.insert("commandsUsed".into(), Value::from(commands_used));
                o.insert("commandsMax".into(), Value::from(max_commands));
            }
            o.insert("corrections".into(), Value::from(checks.corrections));
            o.insert("repeats".into(), Value::from(checks.repeats));
            o.insert(
                "stopped".into(),
                checks.stopped.map_or(Value::Null, |r| Value::from(r.id())),
            );
        }

        // As LOCAL: the last successful request's stats (they stay after a later stop or
        // failure); a stop keeps the partial text.
        let setup = run.setup;
        let details = setup.details;
        let skills = run.skills;
        let skill_cost = (skills.active() || !skills.records.is_empty())
            .then(|| JsonValue::Object(skills.cost()));
        let mut extra_stats = last_good
            .as_ref()
            .map(extra_stats_object)
            .unwrap_or_default();
        // S5: the reply's stats say when its prompt looked truncated (and by how much).
        if let Some(flag) = &run.record.possible_truncation {
            extra_stats.insert("possibleTruncation", JsonValue::from(flag.clone()));
        }
        if stopped {
            self.events.record(
                EventKind::Cancellation,
                format!("A reply from {} was stopped", details.name),
            );
        }
        run.record.commands = lookups
            .iter()
            .filter(|l| l.as_object().is_some_and(|o| o.get("command").is_some()))
            .map(|l| {
                let mut step = l.to_serde_json();
                let mut command = step["command"].take();
                command["id"] = step["id"].take();
                command
            })
            .collect();
        let summary = setup.developer.then(|| {
            let successful_changes = lookups.iter().filter_map(JsonValue::as_object)
                .filter(|step| step.get("change").is_some() && agent::succeeded(step)).count();
            let finished_plan = setup.permission_mode == crate::permissions::mode::Mode::Plan
                && !stopped && error.is_none() && final_reason == FinishReason::Completed
                && !content.trim().is_empty();
            let mut summary = json!({
                "mode": setup.permission_mode.id(), "bundle": setup.agent.json(),
                "totalMs": run.record.total_ms, "stepsUsed": calls_used,
                "lookups": lookups.len() - changes_used - command_steps,
                "changes": successful_changes, "commands": commands_used,
                "stop": if stopped { "stopped" } else if error.is_some() { "failed" }
                    else if final_reason == FinishReason::MaxTokens && context_full { "contextFull" }
                    else if final_reason == FinishReason::MaxTokens { "maxTokens" }
                    else if out_of_steps { "outOfSteps" }
                    else if let Some(reason) = checks.stopped { reason.id() }
                    else if let Some(status) = test_status { status.id() }
                    else { "completed" },
                "planReady": finished_plan, "plan": if finished_plan { Some(js_slice(&content, 6000)) } else { planning },
                "verification": verification, "provenance": provenance,
            });
            if let Some((evidence, verdict)) = &test_evidence {
                summary["testStatus"] = json!(verdict.status.id());
                summary["testEvidence"] = evidence.clone();
            }
            if let Some(note) = &status_line {
                summary["statusLine"] = json!(note);
            }
            summary
        });
        run.record.agent = summary.clone();
        // Each step says where in the reply's text it happened, so it can be read in order.
        let mut skill_records = skills.records;
        place_in_text(&mut lookups, &mut skill_records, &marks);
        let mut message = Message::assistant(AssistantReply {
            id: run.assistant_id,
            content,
            thinking,
            model: details.name.clone(),
            think: if details.thinking {
                JsonValue::Bool(setup.think)
            } else {
                JsonValue::Null
            },
            created_at: run.started_at,
            stopped,
            error,
            stats: last_good.as_ref().map(stats_object),
            context_limit: setup.context_limit,
            extra_stats,
            developer: setup.developer,
            lookups,
            skills: skill_records.into_iter().map(JsonValue::Object).collect(),
            skill_cost,
        });
        // S5: what the page needs to offer the overflow actions (additive keys).
        if let Some((kind, detail)) = failure {
            message.set("errorKind", kind);
            message.set("errorDetail", JsonValue::from(detail));
        }
        if let Some(summary) = summary {
            message.set("agent", JsonValue::from(summary));
        }
        if let Some(usage) = all_rounds.to_object() {
            message.set(super::round_usage::USAGE_KEY, JsonValue::Object(usage));
        }
        if let Some(note) = run.compaction_note.take() {
            message.set("compactionNote", note);
        }
        if let Some(note) = run.plugin_note.take() {
            message.set("pluginNote", note);
        }
        if let Some(note) = run.context_note.take() {
            message.set("contextNote", note);
        }
        // The compact record (S1a): "What was sent" rebuilds the message list on demand.
        #[cfg(test)]
        if self.bench_workspace.is_some() {
            sink(json!({
                "type": "bench_request",
                "request": run.record.to_unbounded_stored_value(),
            }));
        }
        message.set("request", JsonValue::from(run.record.to_stored_value()));
        let to_save = message.clone();
        let failed_compaction = run.failed_compaction;
        let saved = self.store.update(&run.chat_id, move |c| {
            if let Some(range) = &failed_compaction {
                c.set(context::FAILED_COMPACTION, JsonValue::from(range.clone()));
            }
            c.messages_mut().push(to_save);
            c.set_model(&details.name);
            true
        });
        // The reply is on disk: the chat is free for the next turn before the UI hears so.
        drop(guard);
        match saved {
            Ok(Some(chat)) => sink(json!({
                "type": "saved",
                "message": message_json(&message),
                "chat": summary_of(&chat),
                "versions": versions_json(&chat),
            })),
            // Deleted while the reply was being written: there is nothing to save it into.
            Ok(None) => {}
            Err(e) => {
                let text = format!("Could not save the reply in chat {}: {e}", run.chat_id);
                eprintln!("{text}");
                if let Some(log) = &self.log {
                    log.error(
                        "chat",
                        "reply not saved",
                        &[
                            ("chat", run.chat_id.as_str().into()),
                            ("error", applog::text(&e)),
                        ],
                    );
                }
                // The page keeps the reply it has and shows why it was not saved (S1a; it
                // used to wait and then say only "interrupted").
                sink(json!({
                    "type": "save_failed",
                    "reason": save_failed_reason(&e),
                    "message": message_json(&message),
                }));
            }
        }
    }
}

fn offered_names(body: &Value) -> Vec<String> {
    body.get("tools")
        .and_then(Value::as_array)
        .map(|tools| request_record::tool_names(tools))
        .unwrap_or_default()
}

fn has_skill_tool(tools: &Value) -> bool {
    tools.as_array().is_some_and(|tools| {
        tools
            .iter()
            .any(|tool| tool["function"]["name"] == LOAD_SKILL)
    })
}

/// Writes `textAt` on every step and skill record: the length (UTF-16 units) of the reply's
/// text when it happened. `marks`: per round, the records that existed and the text's length
/// when that round's text ended. A `/name` skill record comes before any text.
fn place_in_text(
    lookups: &mut [JsonValue],
    skills: &mut [JsonObject],
    marks: &[(usize, usize, usize)],
) {
    let at = |index: usize, existing: fn(&(usize, usize, usize)) -> usize| {
        marks
            .iter()
            .rev()
            .find(|mark| existing(mark) <= index)
            .map_or(0, |mark| mark.2)
    };
    for (index, step) in lookups.iter_mut().enumerate() {
        if let JsonValue::Object(step) = step {
            step.insert("textAt", JsonValue::from(at(index, |mark| mark.0) as u64));
        }
    }
    for (index, record) in skills.iter_mut().enumerate() {
        record.insert("textAt", JsonValue::from(at(index, |mark| mark.1) as u64));
    }
}

impl ChatService {
    #[allow(clippy::too_many_arguments)]
    fn run_fast_checks(
        &self,
        run: &TurnRun,
        setting: &code_checks::Setting,
        changed: std::collections::BTreeSet<std::path::PathBuf>,
        command_limits: &Value,
        calls: (&mut usize, usize),
        commands: (&mut usize, usize),
        command_steps: &mut usize,
        verification: &mut Vec<Value>,
        evidence: &mut Vec<String>,
        lookups: &mut Vec<JsonValue>,
        energy: &mut ReplyEnergy<'_>,
        cancel: &CancelToken,
        sink: &mut Sink,
    ) -> bool {
        if changed.is_empty() {
            return false;
        }
        let mut failed = false;
        let folders = self.workspace_for(run, Capability::Execute);
        for check in code_checks::detect(setting, changed, &folders) {
            let project = check.project;
            let Some(args) = check.command else {
                verification
                    .push(json!({"kind": "codeCheck", "project": project, "summary": check.note}));
                continue;
            };
            if cancel.is_cancelled() {
                break;
            }
            if *calls.0 >= calls.1 || *commands.0 >= commands.1 {
                let summary = "The run reached its limit before completing the fast code check.";
                evidence.push(summary.to_owned());
                verification.push(
                    json!({"kind": "codeCheck", "project": project, "summary": summary, "notRun": true}),
                );
                continue;
            }
            if !energy.wait(&self.game, cancel, sink) {
                break;
            }
            let outcome = self.command_call(
                run,
                (&args, &args),
                (*commands.0, commands.1),
                command_limits,
                false,
                cancel,
                sink,
            );
            *calls.0 += 1;
            *commands.0 += 1;
            *command_steps += 1;
            failed |= outcome.launched && !outcome.lookup.as_object().is_some_and(agent::succeeded);
            evidence.push(format!(
                "Fast code check in {}\n{}",
                project.display(),
                js_slice(&outcome.model, 1800)
            ));
            verification.push(
                json!({"kind": "codeCheck", "project": project, "lookupId": outcome.id,
                "result": outcome.result, "permission": verdict_json(&outcome.verdict, &[])}),
            );
            lookups.push(outcome.lookup);
        }
        failed
    }

    /// The permission engine's decision for one call, from the settings read now.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn decide(
        &self,
        run: &TurnRun,
        tool: &str,
        args: &Value,
        offered: bool,
        lookups_used: usize,
        max_lookups: usize,
        overwrite: bool,
        task_folders: &[String],
    ) -> Verdict {
        let settings = self.settings.get().ok();
        let state = self.turn_policy(&run.chat_id, &run.setup, settings.as_ref());
        let workspace = match crate::permissions::model::classify(tool) {
            Some(crate::permissions::model::ToolClass::Needs(cap)) if state.remote.is_some() => {
                state.folders_for(cap)
            }
            _ => state.workspace.clone(),
        };
        let scope = if run.setup.plugin_tool(tool).is_some() {
            self.plugin_scope(run, settings.as_ref(), tool)
        } else {
            call_scope(&workspace, tool, args)
        };
        let verdict = evaluate(
            &state,
            &CallFacts {
                tool,
                offered,
                scope: &scope,
                lookups_used,
                max_lookups,
                overwrite,
                task_folders,
            },
        );
        // D20: a plug-in's result in this reply makes every change and plug-in action ask.
        after_outside(verdict, run.outside.as_ref(), state.mode)
    }

    /// Whether the chat's profile grants Read in at least one workspace folder right now.
    /// The self-review sends the changed files' diffs, which include lines the model did not
    /// write. Another computer gets it only while it may read every folder it can change.
    fn review_allowed(&self, run: &TurnRun) -> bool {
        if !run.setup.destination().remote {
            return true;
        }
        if !self.remote_request_allowed(run) {
            return false;
        }
        let settings = self.settings.get().ok();
        let state = self.turn_policy(&run.chat_id, &run.setup, settings.as_ref());
        let read = state.folders_for(Capability::Read);
        !read.is_empty()
            && state
                .folders_for(Capability::Write)
                .iter()
                .all(|folder| read.contains(folder))
    }

    fn read_still_granted(&self, run: &TurnRun) -> bool {
        let settings = self.settings.get().ok();
        let state = self.turn_policy(&run.chat_id, &run.setup, settings.as_ref());
        !state.folders_for(Capability::Read).is_empty()
    }

    fn context_folders(&self, chat_id: &str, candidates: &[String]) -> Vec<String> {
        use crate::permissions::engine::CallScope;
        let settings = self.settings.get().ok();
        let state = self.permissions.state_for(Some(chat_id), settings.as_ref());
        candidates
            .iter()
            .filter(|folder| {
                state.workspace.contains(folder)
                    && dev_tools::TOOL_NAMES.iter().all(|tool| {
                        evaluate(
                            &state,
                            &CallFacts {
                                tool,
                                offered: true,
                                scope: &CallScope::Folders(vec![(*folder).clone()]),
                                lookups_used: 0,
                                max_lookups: 1,
                                overwrite: false,
                                task_folders: &[],
                            },
                        )
                        .decision
                            == Decision::Allow
                    })
            })
            .cloned()
            .collect()
    }

    /// The workspace folders as they are now (re-checked against the folder rules).
    pub(super) fn workspace_for(&self, run: &TurnRun, cap: Capability) -> Vec<String> {
        let settings = self.settings.get().ok();
        let state = self.turn_policy(&run.chat_id, &run.setup, settings.as_ref());
        if state.remote.is_some() {
            state.folders_for(cap)
        } else {
            state.workspace
        }
    }

    /// Records one decision: in the round ("What was sent") and in the log. Never any file
    /// content: the tool, the decision, the rule, the profile and how many folders.
    #[allow(clippy::too_many_arguments)]
    fn note_decision(
        &self,
        round: &mut Round,
        chat_id: &str,
        tool: &str,
        lookup_id: Option<&str>,
        verdict: &Verdict,
        answer: Option<&str>,
        limits: &Value,
        timed_out: bool,
    ) {
        let mut extra: Vec<(&str, Value)> = vec![("tool", Value::from(js_slice(tool, 64)))];
        if let Some(id) = lookup_id {
            extra.push(("lookupId", Value::from(id)));
        }
        if let Some(a) = answer {
            extra.push(("answer", Value::from(a)));
        }
        extra.push(("limits", limits.clone()));
        if timed_out {
            extra.push(("timedOut", Value::Bool(true)));
        }
        round.permissions.push(verdict_json(verdict, &extra));
        // The event log (no content): the tool's name only when it is a plain identifier,
        // because a model can put anything in a tool call's name.
        self.events.record(
            EventKind::PermissionDecision,
            format!(
                "{} {} under the {} profile ({}{})",
                decision_word(verdict.decision),
                event_tool_name(tool),
                verdict.profile.id(),
                verdict.rule,
                if timed_out { ", timed out" } else { "" }
            ),
        );
        if let Some(log) = &self.log {
            let mut fields: Vec<(&str, applog::Value)> = vec![
                ("chat", chat_id.into()),
                ("tool", js_slice(tool, 64).into()),
                ("decision", verdict.decision.id().into()),
                ("rule", verdict.rule.into()),
                ("profile", verdict.profile.id().into()),
                ("scope_folders", verdict.scope.len().into()),
            ];
            if let Some(a) = answer {
                fields.push(("answer", a.into()));
            }
            if timed_out {
                fields.push(("timed_out", "true".into()));
            }
            log.info("permissions", "decision", &fields);
        }
    }
}

/// "Allowed", "Asked about", "Denied" for the event log.
fn thinking_value(setup: &Setup, round: usize, failed: bool, review: bool) -> Value {
    let on = setup.agent.thinks(round, failed, review);
    if on && super::request::graded_thinking(&setup.details) {
        json!(setup.agent.level.id())
    } else {
        json!(on)
    }
}

fn decision_word(d: Decision) -> &'static str {
    match d {
        Decision::Allow => "Allowed",
        Decision::Ask => "Asked about",
        Decision::Deny => "Denied",
    }
}

/// A tool's name as the event log may show it: a plain identifier (letters, digits, `_`, at
/// most 40 characters), otherwise "a tool with an unusual name".
pub(super) fn event_tool_name(tool: &str) -> String {
    let plain = !tool.is_empty()
        && tool.len() <= 40
        && tool.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if plain {
        tool.to_owned()
    } else {
        "a tool with an unusual name".to_owned()
    }
}

/// The limits a decision was made under (its record's `limits`).
fn limits_json(
    lookups_used: usize,
    max_lookups: usize,
    calls_used: usize,
    max_calls: usize,
) -> Value {
    json!({
        "lookupsUsed": lookups_used,
        "maxLookups": max_lookups,
        "callsUsed": calls_used,
        "maxCalls": max_calls,
        "toolTimeoutSecs": TOOL_TIMEOUT.as_secs(),
    })
}

/// Runs one lookup with its own time limit: Stop (the turn's `cancel`) or the limit stops it
/// early. Returns the result and whether the limit was reached.
pub(crate) fn run_tool_with_timeout(
    folders: &[String],
    name: &str,
    args: &Value,
    cancel: &observatory_ollama::CancelToken,
    timeout: Duration,
) -> (JsonObject, bool) {
    let call = observatory_ollama::CancelToken::new();
    let done = std::sync::atomic::AtomicBool::new(false);
    let late = std::sync::atomic::AtomicBool::new(false);
    let started = Instant::now();
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                if cancel.is_cancelled() {
                    call.cancel();
                } else if started.elapsed() >= timeout {
                    late.store(true, std::sync::atomic::Ordering::SeqCst);
                    call.cancel();
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let result = dev_tools::run_tool_cancellable(folders, name, args, &call);
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        result
    });
    // Late when the watcher stopped it, or when it ran past the limit anyway (a step that
    // can't be interrupted); never when Stop ended it.
    let late = late.load(std::sync::atomic::Ordering::SeqCst)
        || (!cancel.is_cancelled() && started.elapsed() >= timeout);
    (result, late)
}

/// Everything a running reply needs (LOCAL's `generate` locals).
pub(super) struct TurnRun {
    pub(super) chat_id: String,
    /// The conversation as sent (the model's copy).
    pub(super) history: Vec<HistoryMessage>,
    pub(super) system_prompt: String,
    /// The chat plus the system prompt without skills, for the skills budget.
    pub(super) base_chars: usize,
    pub(super) setup: Setup,
    pub(super) skills: SkillSession,
    pub(super) record: RequestRecord,
    pub(super) started_at: String,
    pub(super) assistant_id: String,
    /// The first request (built before `start`, so a refused one fails first).
    pub(super) request: Value,
    /// S5: summaries sent in place of the messages they cover.
    pub(super) summaries: Vec<SummarySpan>,
    /// S5: the pre-send estimate of the first request, in tokens.
    pub(super) estimated_tokens: Option<u64>,
    /// H7: the message with the notes chosen from memory, right after the newest user message
    /// (None when memory is off or nothing was chosen).
    pub(super) memory_message: Option<String>,
    /// S16: the message with the passages found in the chat's collections, right after the
    /// newest user message (None when knowledge is off or nothing was found).
    pub(super) knowledge_message: Option<String>,
    /// H5: the workspace context message sent after the newest user message (None when
    /// there is none, or after a read grant was revoked mid-reply).
    pub(super) context_message: Option<String>,
    /// The excerpts in it: each file and its text.
    context_sources: Vec<(String, String)>,
    /// H5: a one-line note for the chat (embedding search unavailable, or the workspace
    /// too large to map in full), at most once per chat for each reason.
    pub(super) context_note: Option<String>,
    /// D20: why a plug-in is missing from this reply, or which of its tools changed.
    pub(super) plugin_note: Option<String>,
    /// D20: the plug-in whose result this reply read first, or read by the reply whose plan it
    /// carries out: from then on commands and changes ask. Before that, the first plug-in whose
    /// tools it is offered, which counts in Bypass. Never cleared.
    pub(super) outside: Option<Outside>,
    compaction_note: Option<String>,
    failed_compaction: Option<Value>,
    pub(super) workspace_folders: Vec<String>,
    /// Review step 1: leading messages left out for another computer (summaries stay off them).
    pub(super) withheld: usize,
}

impl TurnRun {
    /// Whether the reply has tools of its own to run (the workspace's or a plug-in's), so its
    /// calls are checked, answered and counted.
    fn tool_loop(&self) -> bool {
        self.setup.developer || !self.setup.mcp.is_empty()
    }

    /// The texts sent with the question that are not the user's own words, each with what it
    /// is from: knowledge passages, then workspace excerpts.
    pub(super) fn sent_texts(&self) -> Vec<(String, String)> {
        let text = |p: &Value, key: &str| p[key].as_str().unwrap_or_default().to_owned();
        let mut out: Vec<(String, String)> = self
            .record
            .knowledge
            .iter()
            .flat_map(|k| k["passages"].as_array().into_iter().flatten())
            .map(|p| {
                let from = format!("{} › {}", text(p, "collection"), text(p, "file"));
                (from, text(p, "text"))
            })
            .collect();
        if self.context_message.is_some() {
            out.extend(self.context_sources.iter().cloned());
        }
        out
    }

    fn prompt_chars(&self) -> usize {
        self.contexts()
            .into_iter()
            .flatten()
            .fold(self.base_chars, |sum, message| sum + js_len(message))
    }

    /// The messages that go right after the newest question, in the order they are sent.
    pub(super) fn contexts(&self) -> [Option<&str>; 3] {
        [
            self.memory_message.as_deref(),
            self.knowledge_message.as_deref(),
            self.context_message.as_deref(),
        ]
    }
}

impl ChatService {
    /// S5: the event log's view of one finished request (no content: model names, timings,
    /// counts and error kinds only).
    fn note_round(&self, run: &TurnRun, outcome: &TurnOutcome) {
        let model = &run.setup.details.name;
        let server = run.setup.destination().server_name();
        for r in &outcome.retries {
            self.events.record(
                EventKind::Retry,
                format!(
                    "Attempt {} for {model} failed ({}); retried after {:.1} s",
                    r.attempt,
                    retry_reason(server, &r.error),
                    r.waited_ms as f64 / 1000.0
                ),
            );
        }
        if let Some(ms) = outcome
            .stats
            .load_ms
            .filter(|ms| *ms >= MODEL_LOAD_EVENT_MS)
        {
            self.events.record(
                EventKind::ModelLoad,
                format!(
                    "{model} was loaded for a reply ({:.1} s)",
                    ms as f64 / 1000.0
                ),
            );
        }
        match outcome.error.as_ref().map(|e| e.kind) {
            Some(ErrorKind::ContextOverflow { needed, available }) => {
                let n = |v: Option<u64>| v.map_or_else(|| "?".to_owned(), en_gb);
                self.events.record(
                    EventKind::ContextOverflow,
                    format!(
                        "{server} refused a request to {model}: about {} tokens for a context of {}",
                        n(needed),
                        n(available)
                    ),
                );
            }
            Some(kind) => {
                self.events.record(
                    EventKind::Error,
                    format!(
                        "A reply from {model} failed ({})",
                        error_kind_text(server, kind)
                    ),
                );
            }
            None => {}
        }
    }

    /// S5: `{estimated, evaluated, gapPct}` when Ollama evaluated far fewer prompt tokens than
    /// the pre-send estimate (the backstop for an Ollama that ignores `truncate: false`).
    fn truncation_check(&self, run: &TurnRun, outcome: &TurnOutcome) -> Option<Value> {
        let estimated = run.estimated_tokens?;
        let evaluated = outcome.stats.prompt_tokens?;
        if !context::possible_truncation(estimated, evaluated, self.policy) {
            return None;
        }
        self.events.record(
            EventKind::PossibleTruncation,
            format!(
                "{} evaluated {} prompt tokens where about {} were estimated: part of the prompt may be missing",
                run.setup.details.name,
                en_gb(evaluated),
                en_gb(estimated)
            ),
        );
        Some(json!({
            "estimated": estimated,
            "evaluated": evaluated,
            "gapPct": self.policy.truncation_gap_pct,
        }))
    }

    /// S5: the pre-send estimate of `request` for `chat` (as sent: `history` with `active`
    /// summaries), with the effective context and the reply allowance. Labelled an estimate.
    pub(super) fn estimate_of(
        &self,
        chat: &observatory_chats::Chat,
        history: &[HistoryMessage],
        request: &Value,
        active: &[Active],
        setup: &Setup,
        limits: ContextLimits,
    ) -> Value {
        let spans = context::spans(active);
        let summary_chars: usize = spans.iter().map(|s| js_len(&s.message_text())).sum();
        let measured = context::measure(
            request,
            context::attachment_chars(chat, history, &spans),
            summary_chars,
        );
        let calibration = context::calibration(chat);
        let tokens = measured.tokens(calibration);
        let reserve = context::reserve_tokens(&setup.options, limits.effective, self.policy);
        json!({
            "tokens": tokens,
            "chars": measured.chars(),
            "fixedTokens": measured.fixed_tokens(),
            "parts": measured.to_json(),
            "method": calibration.method,
            "charsPerToken": js_number((calibration.chars_per_token * 100.0).round() / 100.0),
            "reserve": reserve,
            "effective": limits.effective,
            "source": limits.source,
            "trained": limits.trained,
            "level": context::level(tokens, reserve, limits.effective, self.policy),
        })
    }
}

/// A number as JavaScript writes it: whole numbers without a fraction, so the `saved` event
/// and the message read back from disk are the same value.
fn js_number(n: f64) -> Value {
    if n.fract() == 0.0 && (0.0..1e15).contains(&n) {
        json!(n as u64)
    } else {
        json!(n)
    }
}

/// Ollama's `load_duration` from which a reply counts as having loaded the model (a warm model
/// reports a few milliseconds).
const MODEL_LOAD_EVENT_MS: u64 = 1000;

/// A retried error in a few words (the event log never quotes an error's own text).
fn retry_reason(server: &str, error: &str) -> String {
    let lower = error.to_ascii_lowercase();
    if lower.contains("not running") || lower.contains("not answering") {
        format!("{server} not answering")
    } else if lower.contains("too long") || lower.contains("in time") {
        "no answer in time".to_owned()
    } else {
        format!("{server} busy")
    }
}

/// An error kind in a few words, for the event log.
fn error_kind_text(server: &str, kind: ErrorKind) -> String {
    match kind {
        ErrorKind::NotRunning => format!("{server} not running"),
        ErrorKind::Timeout => "timed out".to_owned(),
        ErrorKind::Http(status) => format!("{server} answered HTTP {status}"),
        ErrorKind::Protocol => "unreadable reply".to_owned(),
        ErrorKind::Cloud => "cloud model refused".to_owned(),
        ErrorKind::NotLoopback => "address refused".to_owned(),
        ErrorKind::RequestRefused => "request refused".to_owned(),
        ErrorKind::Cancelled => "cancelled".to_owned(),
        ErrorKind::ContextOverflow { .. } => "context overflow".to_owned(),
        ErrorKind::NeedsKey => "the server needs a key".to_owned(),
        ErrorKind::NotSupported => "not supported by the server".to_owned(),
        ErrorKind::Io => "connection problem".to_owned(),
    }
}

/// What `load_skill` answers when it was not offered in the request the model answered.
pub const SKILL_NOT_OFFERED: &str =
    "load_skill was not offered for this request (skill limit or budget reached, or skills off)";
/// How much of a lookup's output the reply keeps.
pub const LOOKUP_OUTPUT_MAX: usize = 20_000;

/// Why a finished reply could not be saved, in plain words for the page (`save_failed`).
pub(super) fn save_failed_reason(e: &observatory_chats::ChatError) -> String {
    use observatory_chats::ChatError;
    use std::io::ErrorKind;
    let why = match e {
        ChatError::Io { source, .. } => match source.kind() {
            ErrorKind::StorageFull => format!(
                "the disk is full ({source}). Free some space, then copy the reply or send the message again."
            ),
            ErrorKind::PermissionDenied => format!(
                "Windows refused to write the chat file ({source}). Another program may be holding it, or the folder may be read-only."
            ),
            _ => source.to_string(),
        },
        other => other.to_string(),
    };
    format!("This reply could not be saved: {why}")
}

pub(super) fn millis(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub(super) fn record_json(o: &JsonObject) -> Value {
    JsonValue::Object(o.clone()).to_serde_json()
}

// ---- tool-call limits (security review 2026-12-09) ------------------------------------------

/// The most tool calls taken from one model response; the rest are dropped before anything is
/// recorded or run.
pub use observatory_ollama::MAX_TOOL_CALLS_PER_RESPONSE;
/// Extra calls one reply may make beyond its lookups and skill loads (unknown or refused names
/// included), before every further call is dropped.
const TOOL_CALL_SLACK: usize = 10;
/// The longest tool name kept (UTF-16 units).
const TOOL_NAME_MAX: usize = 64;
/// The largest tool-call arguments kept, as JSON text; bigger ones are replaced by a note.
const TOOL_ARGS_MAX_BYTES: usize = 8 * 1024;
/// H2: the largest arguments kept for a change (a whole file's new text, or an edit's two
/// blocks, JSON-escaped); `dev/edits.rs` caps the content itself.
const CHANGE_ARGS_MAX_BYTES: usize = 3 * edits::CONTENT_MAX_BYTES;

/// How many tool calls one reply may make in all.
pub(super) fn max_tool_calls_per_reply(max_lookups: usize) -> usize {
    max_lookups
        .saturating_add(MAX_LOADS_PER_REPLY)
        .saturating_add(TOOL_CALL_SLACK)
}

/// Caps one response's tool calls: at most [`MAX_TOOL_CALLS_PER_RESPONSE`], and no more than
/// are left of the reply's `max_total` (`used` counts the calls taken so far, unknown and
/// refused ones too). Names and arguments are cut to size. Returns how many were dropped.
pub(crate) fn limit_tool_calls(
    calls: &mut Vec<(String, Value)>,
    used: &mut usize,
    max_total: usize,
) -> usize {
    let left = max_total.saturating_sub(*used);
    let keep = calls.len().min(MAX_TOOL_CALLS_PER_RESPONSE).min(left);
    let dropped = calls.len() - keep;
    calls.truncate(keep);
    *used += keep;
    for (name, args) in calls.iter_mut() {
        if js_len(name) > TOOL_NAME_MAX {
            *name = js_slice(name, TOOL_NAME_MAX);
        }
        let size = match &*args {
            Value::String(s) => s.len(),
            other => serde_json::to_string(other).map_or(usize::MAX, |t| t.len()),
        };
        let cap = if edits::is_write_tool(name) {
            CHANGE_ARGS_MAX_BYTES
        } else {
            TOOL_ARGS_MAX_BYTES
        };
        if size > cap {
            *args = json!({ "note": format!("arguments left out: {size} bytes, over the limit") });
        }
    }
    dropped
}

// ---- H1: tool-call checks ---------------------------------------------------------------------

/// What one Developer-mode call gets, decided before the permission engine is asked.
#[derive(Clone, Debug)]
pub(super) enum Pre {
    /// Decided and run as usual, with these (checked) arguments.
    Normal(Value),
    /// A command or path corrected before approval.
    Preflight {
        args: Value,
        original: Value,
        path: Option<PathCorrection>,
    },
    /// A redundant workspace prefix had no safe interpretation.
    RefusedPath(String),
    /// Not run: a correction goes back instead (`kind` is the format-error kind).
    Correct { kind: &'static str, text: String },
    /// Not run: the same call was already made in this reply.
    Repeat {
        args: Value,
        path: Option<PathCorrection>,
    },
}

#[derive(Clone, Debug)]
pub(super) struct PathCorrection {
    original: String,
    root: String,
}

impl PathCorrection {
    pub(super) fn keep_scope(&self, verdict: &mut Verdict) {
        if verdict.decision != Decision::Deny
            && !matches!(verdict.scope.as_slice(), [root] if policy::same_folder_text(root, &self.root))
        {
            verdict.decision = Decision::Deny;
            verdict.rule = "workspaceChanged";
            verdict.reason = "The workspace folder for the corrected path changed.".into();
        }
    }

    pub(super) fn annotate(&self, name: &str, ok: bool, output: String) -> String {
        let root = Path::new(&self.root)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let mut parts = Path::new(&self.original).components();
        parts.next();
        let relative = parts.as_path().to_string_lossy();
        let relative = if relative.is_empty() { "." } else { &relative };
        let verb = match (name, ok) {
            ("read_file", true) => "read",
            ("list_folder", true) => "listed",
            ("search_text" | "find_files", true) => "searched",
            ("write_file", true) => "written",
            ("edit_file", true) => "edited",
            _ => "resolved",
        };
        format!(
            "Note: `{}` was {verb} as `{relative}`. The workspace root is `{root}`, and paths are relative to it.\n{output}",
            self.original,
        )
    }
}

fn path_target(name: &str) -> Option<policy::PathTarget> {
    use policy::PathTarget;
    match name {
        "read_file" => Some(PathTarget::File),
        "list_folder" | "search_text" | "find_files" => Some(PathTarget::Folder),
        "edit_file" => Some(PathTarget::Edit),
        "write_file" => Some(PathTarget::Write),
        _ => None,
    }
}

fn lookup_call_key(workspace: &[String], name: &str, args: &Value) -> String {
    if dev_tools::TOOL_NAMES.contains(&name)
        && let Some(path) = args["path"].as_str().filter(|p| !p.trim().is_empty())
        && (path.trim() != "." || workspace.len() == 1 || name == "list_folder")
        && let Ok(place) = policy::resolve_allowed(workspace, path)
    {
        let mut args = args.clone();
        args["path"] = json!(policy::key(&place.abs));
        return toolcheck::call_key(name, &args);
    }
    toolcheck::call_key(name, args)
}

/// One reply's call checks: the corrections sent, the calls made so far (to spot repeats),
/// and why lookups stopped, if they did.
#[derive(Default)]
pub(super) struct CallChecks {
    /// Every correction and repeat sent back, for the request record.
    pub(super) corrections: Vec<Value>,
    /// Corrections decided so far (capped at [`toolcheck::MAX_CORRECTIONS`]).
    sent: usize,
    seen: std::collections::HashSet<String>,
    unavailable: std::collections::HashSet<String>,
    pub(super) repeats: usize,
    /// A call needed a correction after the cap was reached.
    pub(super) over_cap: bool,
    pub(super) stopped: Option<StopReason>,
    /// H2: this reply may change files (the write tools are offered).
    pub(super) edits: bool,
}

impl CallChecks {
    /// H2: after a change, earlier reads are no longer repeats (the file may differ now).
    pub(super) fn forget_calls(&mut self) {
        self.seen.clear();
    }

    fn forget_file_calls(&mut self) {
        self.seen.retain(|key| {
            key.split_once(':')
                .is_some_and(|(name, _)| name == commands::NAME)
        });
    }

    /// Checks offered tools for shape and repeats. Track unavailable developer tools
    /// even when no tools remain on the request.
    pub(super) fn pre(
        &mut self,
        name: &str,
        raw: &Value,
        offered: &[String],
        defs: &[Value],
        workspace: &[String],
    ) -> Pre {
        let is_developer_tool = |name: &str| {
            dev_tools::TOOL_NAMES.contains(&name)
                || edits::is_write_tool(name)
                || name == commands::NAME
        };
        let is_plugin_tool = |name: &str| name.starts_with(crate::mcp::config::PREFIX);
        let is_offered = offered.iter().any(|o| o == name);
        if is_developer_tool(name) && !is_offered {
            let args = parse_arguments(raw.clone());
            if !self.unavailable.insert(toolcheck::call_key(name, &args)) {
                self.repeats += 1;
            }
            return Pre::Normal(args);
        }
        if name == LOAD_SKILL
            || !offered
                .iter()
                .any(|o| is_developer_tool(o) || is_plugin_tool(o))
        {
            return Pre::Normal(parse_arguments(raw.clone()));
        }
        let check = if is_offered {
            toolcheck::check_arguments(name, raw, defs)
        } else {
            Check::Correct {
                kind: "unknown_tool",
                text: toolcheck::unknown_tool(name, defs, !self.edits),
            }
        };
        match check {
            Check::Correct { kind, text } => {
                if self.sent >= toolcheck::MAX_CORRECTIONS {
                    self.over_cap = true;
                    return Pre::Normal(parse_arguments(raw.clone()));
                }
                self.sent += 1;
                Pre::Correct { kind, text }
            }
            Check::Run(args) => {
                let original = args;
                let mut args = original.clone();
                let mut path = None;
                if name == commands::NAME {
                    args = commands::preflight(workspace, args);
                } else if let (Some(target), Some(requested)) =
                    (path_target(name), original["path"].as_str())
                {
                    match policy::redundant_root(workspace, requested, target) {
                        Ok(Some(place)) => {
                            args["path"] = json!(place.abs);
                            path = Some(PathCorrection {
                                original: requested.to_owned(),
                                root: place.root.to_string_lossy().into_owned(),
                            });
                        }
                        Ok(None) => {}
                        Err(refused) => return Pre::RefusedPath(refused.0),
                    }
                }
                if !self.seen.insert(lookup_call_key(workspace, name, &args)) {
                    self.repeats += 1;
                    Pre::Repeat { args, path }
                } else if args != original {
                    Pre::Preflight {
                        args,
                        original,
                        path,
                    }
                } else {
                    Pre::Normal(args)
                }
            }
        }
    }
}

/// The request record's line for calls dropped by [`limit_tool_calls`].
pub(super) fn dropped_calls_result(dropped: usize) -> Value {
    request_record::result_value(
        "(tool calls)",
        ("limit", "not run"),
        "not run",
        &format!("{dropped} more tool calls were dropped: over the limit for one reply"),
    )
}

/// The error when a reply's text and reasoning pass [`MAX_REPLY_BYTES`] across its requests.
pub(super) fn reply_too_long() -> String {
    format!(
        "The reply was stopped: it passed {} MB of text, more than any real answer.",
        MAX_REPLY_BYTES / (1024 * 1024)
    )
}

/// A call's arguments as they arrive, or a note in their place when they are nested so deep that
/// the chat file they are saved in could not be read again.
fn readable_arguments(args: Value) -> Value {
    use crate::mcp::offer::{MAX_DEPTH, too_deep};
    let deep = match &args {
        // As text they are parsed later; text too deep to parse becomes no arguments.
        Value::String(text) => serde_json::from_str(text).is_ok_and(|v| too_deep(&v)),
        other => too_deep(other),
    };
    if deep {
        json!({ "note": format!("arguments left out: nested over {MAX_DEPTH} levels deep, over the limit") })
    } else {
        args
    }
}

/// A tool call's arguments: an object, or JSON text holding one (else `{}`), as LOCAL.
pub(super) fn parse_arguments(args: Value) -> Value {
    match args {
        Value::Null => json!({}),
        Value::String(s) => serde_json::from_str(&s).unwrap_or_else(|_| json!({})),
        other => other,
    }
}

/// LOCAL's stored stats: its `streamChat` keys, in its order (`contextLimit` is added when the
/// message is built).
pub fn stats_object(stats: &TurnStats) -> JsonObject {
    let mut o = JsonObject::new();
    o.insert("doneReason", stats.done_reason.clone());
    o.insert("promptTokens", stats.prompt_tokens);
    o.insert("outputTokens", stats.output_tokens);
    o.insert("totalMs", stats.total_ms);
    o.insert("evalMs", stats.eval_ms);
    o
}

/// Observatory's own measurements, stored after LOCAL's keys (and after `contextLimit`).
/// Speed is rounded to 0.01 tokens per second.
pub fn extra_stats_object(stats: &TurnStats) -> JsonObject {
    let mut o = JsonObject::new();
    o.insert("timeToFirstTokenMs", stats.time_to_first_token_ms);
    // Written as JavaScript would: a whole number without a fraction, so the reply in the
    // `saved` event and the one read back from disk are the same value.
    let rate = stats
        .decode_tokens_per_sec
        .map(|r| (r * 100.0).round() / 100.0)
        .map(|r| {
            if r.fract() == 0.0 && r < 1e15 {
                JsonValue::from(r as u64)
            } else {
                JsonValue::from(r)
            }
        });
    o.insert("decodeTokensPerSec", rate);
    o.insert("loadMs", stats.load_ms);
    o.insert("promptEvalMs", stats.prompt_eval_ms);
    o
}

/// The stored error for a failed reply, with LOCAL's wording for an over-long chat.
/// Puts the size to send into an already built request body.
fn set_num_ctx(body: &mut Value, context: Option<&Value>) {
    if let Some(options) = body.get_mut("options").and_then(Value::as_object_mut) {
        match context {
            Some(context) => options.insert("num_ctx".into(), context.clone()),
            None => options.remove("num_ctx"),
        };
    }
}

pub(super) fn failure_text(error: Option<&OllamaError>, context_limit: Option<u64>) -> String {
    // S5: a typed overflow carries its plain-English text and token counts. Without counts
    // (Ollama's older wording) LOCAL's text below is kept.
    if let Some(e) = error
        && let ErrorKind::ContextOverflow { needed, available } = e.kind
        && (needed.is_some() || available.is_some())
    {
        return e.message.clone();
    }
    let message = error.map(|e| e.message.as_str()).unwrap_or_default();
    if message
        .to_lowercase()
        .contains("longer than the context length")
        || error.is_some_and(|e| matches!(e.kind, ErrorKind::ContextOverflow { .. }))
    {
        let limit = context_limit
            .map(|n| format!(" ({} tokens)", en_gb(n)))
            .unwrap_or_default();
        return format!(
            "This is too long for the model's memory{limit}. Attach a smaller file or just the \
             pages you need, or start a new chat. A long book needs to be split into parts."
        );
    }
    if message.is_empty() {
        "Something went wrong".to_owned()
    } else {
        message.to_owned()
    }
}
