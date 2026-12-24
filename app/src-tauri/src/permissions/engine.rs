//! The decision for every tool call ([`evaluate`], pure) and the session state behind it
//! ([`PermissionEngine`]: each chat's profile, "Allow for this chat" approvals, raise tokens).
//!
//! **Evaluation order** (first match wins; the default is deny):
//! 1. the call's own limits: a known tool not offered in this request, the per-reply lookup
//!    limit, an unknown tool name → deny;
//! 2. `load_skill` → allow (text only, allowed in every profile) when it was offered;
//! 3. a capability with nothing behind it yet (network) → deny;
//! 4. the profile does not grant the capability → deny;
//! 5. the call reaches outside the workspace folders or its remote origin's scope → deny;
//! 6. saved rules, strictest first: a matching **deny** rule → deny; a matching **ask** rule →
//!    ask;
//! 7. an approval that covers the call: an "Allow for this chat" session approval or a saved
//!    "always" allow rule → allow on this PC's Ollama;
//! 8. the profile's own answer for what it grants: **ask** when "Ask before each lookup" is on,
//!    else **allow**.
//!
//! **H2, changes (the Write capability).** Steps 1 to 6 apply as above (the limit is the
//! reply's change limit). Then: moving, deleting and replacing a whole existing file always
//! **ask** (rule `alwaysConfirm`), whatever else says; chat approvals and saved allow rules
//! never cover a change; and the edit approval decides the rest ([`EditApproval`]): "Ask before
//! each edit" **asks**, "Ask once per task" **allows** in the folders the owner allowed for this
//! reply and **asks** otherwise, "Allow in the workspace folders" **allows**.
//!
//! **D20, plug-in tools** (`mcp__…`). Step 1 applies as above. Then: never for a model on
//! another computer; the profile must be Coding; the plug-in must be enabled and switched on
//! in this chat, and the tool switched on; a saved deny rule denies; Plan mode denies every
//! kind but Reads and Uses the network; a saved ask rule and the kind "Not sure" ask; then the
//! tool's own setting answers. Chat approvals, saved allow rules and Bypass never apply.
//!
//! **H7, `remember`.** Step 1 applies as above (its own limit). Then: never for a model on
//! another computer, denied when proposing notes is off, else **ask**, in every mode, Bypass
//! included. Approvals and saved rules never apply.
//!
//! **After a plug-in's result entered a reply** ([`after_outside`]), every later command, file
//! change and plug-in call that does more than read asks, in every mode, Bypass included.
//!
//! So deny > ask > allow among rules, an approval can never override a deny or an explicit
//! ask rule, and nothing outside the profile and the workspace is ever allowed. "Ask before
//! each lookup" is the profile's fallback (step 8), not a rule, which is why an approval the
//! owner gave (step 7) answers it.
//!
//! **Where the state comes from.** [`PermissionEngine::state_for`] builds a [`PolicyState`]
//! from the settings read **now** (the profile default, the workspace folders re-checked
//! against the folder rules, "Ask before each lookup", saved rules) and this session's
//! choices. The turn calls it right before each tool runs, so a revocation takes effect at the
//! next call, mid-reply.
//!
//! **Profiles are session state** (each chat's choice lives in memory, keyed by chat id; a chat
//! with no choice uses the default). They are deliberately **not** stored in the chat file: a
//! chat file can come from an import, a restored backup or a hand edit, and none of those may
//! ever carry authority. Approvals last for the session too (D17). The default profile is
//! persisted, as `mode` in `settings.json` (see [`default_profile`]).

use super::confirm::{Confirmation, Confirmer, RaiseAction};
use super::mode::Mode;
use super::model::{Capability, Decision, EditApproval, ProfileId, Scope, ToolClass, classify};
use super::rules::{SavedRule, saved_rules};
use crate::dev::policy::{Place, resolve_allowed, resolve_place, usable_folders};
use observatory_chats::Settings;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// How long one tool call may run before it is stopped (the searches also stop themselves
/// after 8 s; a read is bounded by size).
pub const TOOL_TIMEOUT: Duration = Duration::from_secs(20);

/// The settings' persisted default profile (D17 mapping, see the contract doc "Stage S2b"):
/// LOCAL's `mode` key holds it, `developer` = Coding and anything else = Chat Only (the
/// default). Read at every use, nothing is rewritten: idempotent by construction.
pub fn default_profile(settings: &Settings) -> ProfileId {
    if settings.mode() == "developer" {
        ProfileId::Coding
    } else {
        ProfileId::ChatOnly
    }
}

/// `mode` for a default profile. Only available profiles can be stored.
pub fn mode_for(profile: ProfileId) -> Option<&'static str> {
    match profile {
        ProfileId::ChatOnly => Some("chat"),
        ProfileId::Coding => Some("developer"),
        ProfileId::ChatWeb | ProfileId::CodingWeb => None,
    }
}

/// An "Allow for this chat" approval: bound to the chat, the capability, the scope and the tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approval {
    pub chat: String,
    pub capability: Capability,
    pub scope: Scope,
    pub tool: String,
}

/// Everything a decision depends on, read fresh for one call.
#[derive(Clone, Debug, Default)]
pub struct PolicyState {
    pub profile: Option<ProfileId>,
    /// The workspace folders that pass the folder rules right now.
    pub workspace: Vec<String>,
    /// "Ask before each lookup".
    pub ask_first: bool,
    pub rules: Vec<SavedRule>,
    /// This chat's session approvals.
    pub approvals: Vec<Approval>,
    /// H2: how changes are approved.
    pub edit_approval: EditApproval,
    pub mode: Mode,
    /// D20: the plug-ins switched on in this chat.
    pub plugins: Vec<String>,
    /// H7: project memory is on and the model may propose notes.
    pub proposals: bool,
    /// None is this PC's local Ollama. A remote destination carries only its own grants.
    pub remote: Option<crate::remote_ollama::WorkspaceAccess>,
}

impl PolicyState {
    pub fn profile(&self) -> ProfileId {
        self.profile.unwrap_or(ProfileId::ChatOnly)
    }

    pub fn folders_for(&self, capability: Capability) -> Vec<String> {
        if !self.profile().grants_capability(capability) {
            return Vec::new();
        }
        self.workspace
            .iter()
            .filter(|folder| {
                self.remote
                    .as_ref()
                    .is_none_or(|access| access.includes(capability, folder))
            })
            .cloned()
            .collect()
    }
}

/// Where one call reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallScope {
    /// No scope (`load_skill`).
    None,
    /// These workspace folders (one when a path was given, all for a search without one).
    Folders(Vec<String>),
    FolderDeletion(Vec<String>),
    /// Outside every workspace folder, or refused by the folder rules: the reason.
    Outside(String),
    /// D20: a plug-in's tool, with its stored facts as read now.
    Plugin(PluginFacts),
}

/// What is known about a plug-in's tool when a call to it is decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginFacts {
    /// The plug-in's id.
    pub server: String,
    pub name: String,
    /// Set up, confirmed and not switched off.
    pub enabled: bool,
    pub kind: crate::mcp::config::Kind,
    /// Off when the tool is not known any more.
    pub setting: crate::mcp::config::ToolSetting,
}

impl CallScope {
    pub fn folders(&self) -> &[String] {
        match self {
            Self::Folders(f) | Self::FolderDeletion(f) => f,
            _ => &[],
        }
    }
}

/// The scope of a call to `tool` with `args`, against the workspace. Resolved with the same
/// rule the tools use ([`resolve_allowed`]); the tools check again when they open anything.
pub fn call_scope(workspace: &[String], tool: &str, args: &Value) -> CallScope {
    if classify(tool) == Some(ToolClass::Needs(Capability::Write)) {
        return change_scope(workspace, tool, args);
    }
    if tool == crate::dev::commands::NAME {
        return match crate::dev::commands::working_folder(workspace, args) {
            Ok(place) => CallScope::Folders(vec![place.root.display().to_string()]),
            Err(e) => CallScope::Outside(e),
        };
    }
    if classify(tool) != Some(ToolClass::Needs(Capability::Read)) {
        return CallScope::None;
    }
    let path = match args.get("path") {
        Some(Value::String(s)) => Some(s.trim()),
        _ => None,
    };
    match path {
        Some(p) if !p.is_empty() && p != "." => match resolve_allowed(workspace, p) {
            Ok(place) => CallScope::Folders(vec![place.root.display().to_string()]),
            Err(r) => CallScope::Outside(r.0),
        },
        // No path (or "."): the tools use every workspace folder (".": the only one).
        _ if workspace.is_empty() => CallScope::Outside(
            "No folders are allowed. The owner can add some in Developer mode.".to_owned(),
        ),
        _ => CallScope::Folders(workspace.to_vec()),
    }
}

/// H2: the scope of a change: the workspace folder of every path it names (`path`, or `from`
/// and `to`), resolved with the rule the write tools use (a path may not exist yet). A change
/// with no path, or any path refused by the folder rules, is outside.
fn change_scope(workspace: &[String], tool: &str, args: &Value) -> CallScope {
    let paths: Vec<&str> = ["path", "from", "to"]
        .iter()
        .filter_map(|k| args.get(*k).and_then(Value::as_str))
        .collect();
    if paths.is_empty() {
        return CallScope::Outside("No path was given.".to_owned());
    }
    let mut roots: Vec<String> = Vec::new();
    let mut folder_delete = false;
    for p in paths {
        let root = match resolve_place(workspace, p) {
            Ok(Place::Existing(a)) => {
                folder_delete |= tool == "delete"
                    && crate::dev::policy::open_allowed(&a).is_ok_and(|item| item.dir);
                a.root
            }
            Ok(Place::New(n)) => n.root,
            Err(r) => return CallScope::Outside(r.0.replace("never read", "never changed")),
        };
        let root = root.display().to_string();
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    if folder_delete {
        CallScope::FolderDeletion(roots)
    } else {
        CallScope::Folders(roots)
    }
}

/// The facts of one call that are not policy.
#[derive(Clone, Debug)]
pub struct CallFacts<'a> {
    pub tool: &'a str,
    /// Offered in the request the model answered.
    pub offered: bool,
    pub scope: &'a CallScope,
    /// Calls of this kind used so far in the reply, and the most allowed: lookups for reads,
    /// changes for writes (H2).
    pub lookups_used: usize,
    pub max_lookups: usize,
    /// H2: a `write_file` that would replace a whole existing file (always asked about).
    pub overwrite: bool,
    /// H2: the folders the owner allowed changes in for the rest of this reply ("Ask once per
    /// task").
    pub task_folders: &'a [String],
}

/// Why a call got its decision: a stable id for the record and plain words for the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub decision: Decision,
    pub rule: &'static str,
    pub reason: String,
    pub capability: Option<Capability>,
    pub profile: ProfileId,
    pub scope: Vec<String>,
}

fn rule_covers(rule: &SavedRule, cap: Capability, tool: &str, folders: &[String]) -> bool {
    rule.capability == cap
        && rule.tool == tool
        && !folders.is_empty()
        && folders
            .iter()
            .all(|f| rule.scope.covers(&Scope::folder(f.as_str())))
}

/// The decision for one call (see the module docs for the order). Pure: no disk, no clock.
pub fn evaluate(state: &PolicyState, call: &CallFacts) -> Verdict {
    let profile = state.profile();
    let class = classify(call.tool);
    let folders = call.scope.folders().to_vec();
    let verdict = |decision, rule, reason: String, capability| Verdict {
        decision,
        rule,
        reason,
        capability,
        profile,
        scope: folders.clone(),
    };
    let capability = match class {
        Some(ToolClass::Needs(c)) => Some(c),
        _ => None,
    };
    // 1. The call's own limits (security review 2026-12-09), checked before anything else.
    if class.is_some() && !call.offered {
        return verdict(
            Decision::Deny,
            "notOffered",
            "not offered in this request".to_owned(),
            capability,
        );
    }
    if class != Some(ToolClass::Skill) && call.lookups_used >= call.max_lookups {
        let what = match capability {
            _ if class == Some(ToolClass::Remember) => "proposed notes",
            Some(Capability::Write) => "changes",
            Some(Capability::Execute) => "commands",
            _ => "lookups",
        };
        return verdict(
            Decision::Deny,
            "limit",
            format!(
                "the limit of {} {what} per reply was reached",
                call.max_lookups
            ),
            capability,
        );
    }
    let Some(class) = class else {
        return verdict(
            Decision::Deny,
            "unknownTool",
            "Observatory has no tool with this name".to_owned(),
            None,
        );
    };
    if class == ToolClass::Mcp {
        return plugin_verdict(state, call, verdict);
    }
    if class == ToolClass::Remember {
        return remember_verdict(state, verdict);
    }
    // 2. Skills are text.
    let ToolClass::Needs(cap) = class else {
        return verdict(
            Decision::Allow,
            "skill",
            "load_skill returns a turned-on skill's text; every profile allows it".to_owned(),
            None,
        );
    };
    // 3. Nothing behind it yet.
    if let Err(why) = cap.available() {
        return verdict(Decision::Deny, "unavailable", why.to_owned(), Some(cap));
    }
    // 4. The profile.
    if !profile.grants_capability(cap) {
        return verdict(
            Decision::Deny,
            "profile",
            format!("{} does not let the model {}", profile.label(), cap.label()),
            Some(cap),
        );
    }
    // 5. The workspace.
    if let CallScope::Outside(why) = call.scope {
        return verdict(Decision::Deny, "outsideWorkspace", why.clone(), Some(cap));
    }
    if folders.is_empty() {
        return verdict(
            Decision::Deny,
            "outsideWorkspace",
            "no workspace folder applies".to_owned(),
            Some(cap),
        );
    }
    if let Some(access) = &state.remote
        && folders.iter().any(|folder| !access.includes(cap, folder))
    {
        return verdict(
            Decision::Deny,
            "remoteWorkspace",
            "This model's computer has no approval for this workspace action.".into(),
            Some(cap),
        );
    }
    // 6. Saved deny, then ask rules. A deny rule touching any folder of the call wins.
    let touches = |r: &SavedRule| {
        r.capability == cap
            && r.tool == call.tool
            && folders.iter().any(|f| {
                let s = Scope::folder(f.as_str());
                r.scope.covers(&s) || s.covers(&r.scope)
            })
    };
    if let Some(r) = state
        .rules
        .iter()
        .find(|r| r.effect == Decision::Deny && touches(r))
    {
        return verdict(
            Decision::Deny,
            "savedDeny",
            format!("a saved rule denies {} in {}", r.tool, r.scope.text()),
            Some(cap),
        );
    }
    if state.mode == Mode::Plan && cap == Capability::Write {
        return verdict(
            Decision::Deny,
            "planReadOnly",
            "Plan mode does not change files.".into(),
            Some(cap),
        );
    }
    if let Some(r) = state
        .rules
        .iter()
        .find(|r| r.effect == Decision::Ask && touches(r))
    {
        return verdict(
            Decision::Ask,
            "savedAsk",
            format!("a saved rule asks before {} in {}", r.tool, r.scope.text()),
            Some(cap),
        );
    }
    // H2: changes are decided by the edit approval alone (after the deny and ask rules).
    if cap == Capability::Write {
        return change_verdict(state, call, &folders, verdict);
    }
    if cap == Capability::Execute {
        return verdict(
            Decision::Ask,
            "askCommand",
            "Commands require approval.".into(),
            Some(cap),
        );
    }
    // 7. Approvals.
    let approved = state.approvals.iter().find(|a| {
        a.capability == cap
            && a.tool == call.tool
            && folders
                .iter()
                .all(|f| a.scope.covers(&Scope::folder(f.as_str())))
    });
    if state.remote.is_none() && approved.is_some() {
        return verdict(
            Decision::Allow,
            "chatApproval",
            format!("you allowed {} for this chat", call.tool),
            Some(cap),
        );
    }
    if state.remote.is_none()
        && let Some(r) = state
            .rules
            .iter()
            .find(|r| r.effect == Decision::Allow && rule_covers(r, cap, call.tool, &folders))
    {
        return verdict(
            Decision::Allow,
            "savedAllow",
            format!("you always allow {} in {}", r.tool, r.scope.text()),
            Some(cap),
        );
    }
    // 8. The profile's own answer.
    if state.ask_first {
        return verdict(
            Decision::Ask,
            "askFirst",
            "Ask before each lookup is on".to_owned(),
            Some(cap),
        );
    }
    verdict(
        Decision::Allow,
        "profile",
        format!(
            "{} lets the model {} in the workspace",
            profile.label(),
            cap.label()
        ),
        Some(cap),
    )
}

/// H7: the decision for a proposed note. It is shown to future chats, so nothing but the card
/// allows it: no mode, saved rule or approval is looked at.
fn remember_verdict(
    state: &PolicyState,
    verdict: impl Fn(Decision, &'static str, String, Option<Capability>) -> Verdict,
) -> Verdict {
    let deny = |rule, reason: &str| verdict(Decision::Deny, rule, reason.to_owned(), None);
    if state.remote.is_some() {
        return deny(
            "memoryRemote",
            "a model on another computer can't propose notes",
        );
    }
    if !state.proposals || !state.profile().grants_capability(Capability::Read) {
        return deny("memoryOff", "proposing notes is switched off");
    }
    verdict(
        Decision::Ask,
        "memoryProposal",
        "Every note for memory needs your approval, in every mode.".to_owned(),
        None,
    )
}

/// Apply command-specific rules after resolving the launcher and checking the floor.
#[cfg(test)]
pub fn command_verdict(
    verdict: Verdict,
    plan: &crate::dev::commands::Plan,
    settings: &Settings,
    mode: Mode,
) -> Verdict {
    command_verdict_for(verdict, plan, settings, mode, false)
}

pub fn command_verdict_for(
    mut verdict: Verdict,
    plan: &crate::dev::commands::Plan,
    settings: &Settings,
    mode: Mode,
    remote: bool,
) -> Verdict {
    if verdict.decision == Decision::Deny {
        return verdict;
    }
    let (decision, rule, reason) = if mode == Mode::Plan {
        if verdict.rule != "savedAsk" && plan.readonly_git() {
            (
                Decision::Allow,
                "safeGit",
                "Plan allows this restricted read-only Git command.",
            )
        } else {
            (
                Decision::Deny,
                "planReadOnly",
                "Plan allows structured reads and restricted Git commands in checked repositories with plain, single-link files.",
            )
        }
    } else if verdict.rule == "savedAsk" {
        return verdict;
    } else if mode == Mode::Bypass {
        (
            Decision::Allow,
            "bypass",
            "Bypass allows this command after safety checks.",
        )
    } else if plan.requires_approval() {
        (
            Decision::Ask,
            "inlineApproval",
            "Inline code or a shell needs approval for this call.",
        )
    } else if mode == Mode::Auto && plan.auto_ask() {
        (
            Decision::Ask,
            "autoAsk",
            "Auto asks before installs, transfers, and potentially broad changes.",
        )
    } else if mode == Mode::Auto && plan.readonly_git() {
        (
            Decision::Allow,
            "safeGit",
            "Auto allows this restricted read-only Git command.",
        )
    } else if mode == Mode::Auto
        && let Some((runner, project)) = plan.project_check()
    {
        if remote {
            // These runners execute project code and can load inputs outside the workspace.
            // Only the restricted Git path above proves containment. A file snapshot here
            // could not establish that all executable inputs were unchanged.
            (
                Decision::Ask,
                "remoteProjectCheck",
                "Approve this run. Project code and its dependencies can change between runs.",
            )
        } else if super::mode::changed_remotely(settings, &project) {
            (
                Decision::Ask,
                "trustProject",
                "A model on another computer may have changed files in this project. Trust it again to run its tests, builds and code checks?",
            )
        } else if super::mode::project_is_trusted(settings, runner, &project) {
            (
                Decision::Allow,
                "trustedProject",
                "Auto allows this command in a project you trust.",
            )
        } else {
            (
                Decision::Ask,
                "trustProject",
                "Trust this project to run its tests, builds and code checks?",
            )
        }
    } else if !remote
        && crate::dev::commands::rules(settings)
            .iter()
            .any(|r| r.matches(plan) && super::mode::rule_is_current(settings, r))
    {
        (
            Decision::Allow,
            "commandAllowList",
            "The project command allow-list covers this program and argument prefix.",
        )
    } else if mode == Mode::Auto {
        (
            Decision::Ask,
            "autoAsk",
            "Auto asks because no automatic rule covers this command.",
        )
    } else {
        return verdict;
    };
    verdict.decision = decision;
    verdict.rule = rule;
    verdict.reason = reason.into();
    verdict
}

/// Apply the Auto file-count threshold once the move planner has checked the subtree.
pub fn planned_change_verdict(mut verdict: Verdict, mode: Mode, broad_move: bool) -> Verdict {
    if verdict.decision == Decision::Allow && mode == Mode::Auto && broad_move {
        verdict.decision = Decision::Ask;
        verdict.rule = "autoBroadMove";
        verdict.reason =
            "Auto asks before moving more than 20 files or a folder with an uncertain file count."
                .into();
    }
    verdict
}

/// D20: the decision for a plug-in's tool, after step 1 (see the module docs).
fn plugin_verdict(
    state: &PolicyState,
    call: &CallFacts,
    verdict: impl Fn(Decision, &'static str, String, Option<Capability>) -> Verdict,
) -> Verdict {
    use crate::mcp::config::{Kind, ToolSetting};
    let CallScope::Plugin(facts) = call.scope else {
        return verdict(
            Decision::Deny,
            "pluginOff",
            "no plug-in has this tool any more".to_owned(),
            None,
        );
    };
    let cap = facts.kind.capability();
    let deny = |rule, why: String| verdict(Decision::Deny, rule, why, cap);
    if state.remote.is_some() {
        return deny(
            "pluginRemote",
            "plug-ins are not available to a model on another computer".to_owned(),
        );
    }
    // Coding only: the web profiles are not built, and Chat Only has no tools.
    let needs = match facts.kind {
        Kind::Read | Kind::Network => Capability::Read,
        Kind::Write => Capability::Write,
        Kind::Execute | Kind::NotSure => Capability::Execute,
    };
    if !state.profile().grants_capability(needs) {
        return deny(
            "profile",
            format!(
                "{} does not let the model use plug-ins",
                state.profile().label()
            ),
        );
    }
    if !facts.enabled || !state.plugins.contains(&facts.server) {
        return deny(
            "pluginOff",
            format!("the plug-in {} is switched off for this chat", facts.name),
        );
    }
    if facts.setting == ToolSetting::Off {
        return deny(
            "pluginToolOff",
            format!("this tool of {} is switched off", facts.name),
        );
    }
    let scope = Scope::Server(facts.server.clone());
    let saved = |effect| {
        state
            .rules
            .iter()
            .any(|r| r.effect == effect && r.tool == call.tool && r.scope.covers(&scope))
    };
    if saved(Decision::Deny) {
        return deny(
            "savedDeny",
            format!("a saved rule denies this tool of {}", facts.name),
        );
    }
    if state.mode == Mode::Plan && !matches!(facts.kind, Kind::Read | Kind::Network) {
        return deny(
            "planReadOnly",
            "Plan mode only runs plug-in tools you marked as reading or using the network."
                .to_owned(),
        );
    }
    let (decision, rule, reason) = if saved(Decision::Ask) {
        (
            Decision::Ask,
            "savedAsk",
            format!("a saved rule asks before this tool of {}", facts.name),
        )
    } else if facts.kind == Kind::NotSure {
        (
            Decision::Ask,
            "pluginNotSure",
            "You marked what this tool does as not sure, so it always asks.".to_owned(),
        )
    } else if facts.setting == ToolSetting::Allow {
        (
            Decision::Allow,
            "pluginAllowed",
            "you allow this plug-in tool without asking".to_owned(),
        )
    } else {
        (
            Decision::Ask,
            "pluginAsk",
            "This plug-in tool asks every time.".to_owned(),
        )
    };
    verdict(decision, rule, reason, cap)
}

/// The plug-in whose text a reply works from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outside {
    pub name: String,
    pub how: Came,
}

/// How a plug-in's text reached the reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Came {
    /// A call's result, in this reply.
    Result,
    /// With the plan this reply carries out.
    Plan,
    /// Only its tools' own descriptions, sent because the plug-in is on. They count in Bypass,
    /// where nothing else would ask.
    Offered,
}

impl Came {
    pub fn id(self) -> &'static str {
        match self {
            Self::Result => "result",
            Self::Plan => "plan",
            Self::Offered => "offered",
        }
    }
}

/// The approval gate after outside content: once text from the plug-in `outside` has entered a
/// reply (or the plan it carries out), a step that runs a command, changes files or does more than read asks, whatever the
/// mode, the saved approvals or the project trust say. A denial stays a denial.
pub fn after_outside(mut verdict: Verdict, outside: Option<&Outside>, mode: Mode) -> Verdict {
    // A proposed note always asks already, and its card says what was read before it.
    let reads = verdict.capability == Some(Capability::Read)
        || matches!(verdict.rule, "skill" | "memoryProposal");
    if let Some(Outside { name, how }) = outside
        && verdict.decision != Decision::Deny
        && !reads
        // A plug-in tool you let run without asking keeps that until a result came in.
        && (*how != Came::Offered || (mode == Mode::Bypass && verdict.rule != "pluginAllowed"))
    {
        verdict.decision = Decision::Ask;
        verdict.rule = AFTER_PLUGIN;
        verdict.reason = if *how == Came::Offered {
            format!(
                "The plug-in {name} is on in this reply, and its own descriptions of its tools are sent to the model. They come from outside Observatory and could try to steer it, so Bypass asks before every command and change while a plug-in is on."
            )
        } else {
            format!(
                "{} a result from the plug-in {name}. That text comes from outside Observatory and could try to steer the model, so every command and change after it needs your approval, in every mode.",
                if *how == Came::Plan {
                    "The plan you approved was written after reading"
                } else {
                    "This reply has read"
                }
            )
        };
    }
    verdict
}

/// The rule id of [`after_outside`].
pub const AFTER_PLUGIN: &str = "afterPlugin";

/// H2: the decision for a change, after steps 1 to 6.
fn change_verdict(
    state: &PolicyState,
    call: &CallFacts,
    folders: &[String],
    verdict: impl Fn(Decision, &'static str, String, Option<Capability>) -> Verdict,
) -> Verdict {
    let cap = Some(Capability::Write);
    if state.mode == Mode::Auto && matches!(call.scope, CallScope::FolderDeletion(_)) {
        return verdict(
            Decision::Ask,
            "autoFolderDelete",
            "Auto asks before deleting a folder.".into(),
            cap,
        );
    }
    if matches!(state.mode, Mode::AcceptEdits | Mode::Auto | Mode::Bypass) {
        return verdict(
            Decision::Allow,
            "modeEdit",
            format!(
                "{} allows a checkpointed change within the workspace.",
                state.mode.label()
            ),
            cap,
        );
    }
    if crate::dev::edits::always_confirmed(call.tool) || call.overwrite {
        return verdict(
            Decision::Ask,
            "alwaysConfirm",
            if call.overwrite {
                "replacing a whole existing file is always confirmed".to_owned()
            } else {
                format!("{} is always confirmed", call.tool)
            },
            cap,
        );
    }
    match state.edit_approval {
        EditApproval::AllowInFolder => verdict(
            Decision::Allow,
            "editsAllowed",
            "Allow in the workspace folders is on".to_owned(),
            cap,
        ),
        EditApproval::OncePerTask
            if folders.iter().all(|f| {
                call.task_folders
                    .iter()
                    .any(|t| Scope::folder(t.as_str()).covers(&Scope::folder(f.as_str())))
            }) =>
        {
            verdict(
                Decision::Allow,
                "taskApproval",
                "you allowed changes for this reply".to_owned(),
                cap,
            )
        }
        EditApproval::OncePerTask => verdict(
            Decision::Ask,
            "askOnce",
            "Ask once per task: the first change of this reply in this folder".to_owned(),
            cap,
        ),
        EditApproval::AskEach => verdict(
            Decision::Ask,
            "askEachEdit",
            "Ask before each edit is on".to_owned(),
            cap,
        ),
    }
}

/// The engine's session state.
#[derive(Default)]
struct Session {
    /// Each chat's own profile (chat id → profile). Chats not listed use the default.
    chats: HashMap<String, ProfileId>,
    /// The profile chosen for the next new chat (before it has an id).
    next_chat: Option<ProfileId>,
    next_mode: Option<Mode>,
    /// D20: the plug-ins switched on in each chat, and for the next new chat. Session state,
    /// like the profile: a chat file never carries it.
    plugins: HashMap<String, Vec<String>>,
    next_plugins: Vec<String>,
    bypass: std::collections::HashSet<String>,
    approvals: Vec<Approval>,
    /// Issued raise tokens: id → the action binding they were issued for.
    tokens: HashMap<u64, String>,
}

/// A confirmation that the owner approved exactly one [`RaiseAction`]. Made only by
/// [`PermissionEngine::request_raise`] after the native dialog said yes; consumed by
/// [`PermissionEngine::redeem`]. Not `Clone`, no public fields.
#[derive(Debug)]
pub struct RaiseToken {
    id: u64,
    binding: String,
}

#[cfg(test)]
impl RaiseToken {
    /// The same id and binding again, as someone replaying a captured token would hold.
    pub fn copy_for_tests(&self) -> Self {
        Self {
            id: self.id,
            binding: self.binding.clone(),
        }
    }
}

/// The single authority for tool permissions. One per app, shared by the chat service and the
/// permission commands.
pub struct PermissionEngine {
    session: Mutex<Session>,
    confirmer: Arc<dyn Confirmer>,
    next_token: AtomicU64,
    /// Held while a confirmation is open: one dialog at a time, others refused, never queued.
    dialog: Mutex<()>,
}

/// What the page is told when a raise was not confirmed.
pub const NOT_CONFIRMED: &str = "Not changed: you did not confirm it.";

/// What the page is told when a confirmation is already open.
pub const DIALOG_BUSY: &str =
    "Another confirmation window is already open. Answer it first; nothing was changed.";

impl PermissionEngine {
    pub fn new(confirmer: Arc<dyn Confirmer>) -> Self {
        Self {
            session: Mutex::default(),
            confirmer,
            next_token: AtomicU64::new(1),
            dialog: Mutex::new(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Session> {
        self.session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    // ---- profiles -------------------------------------------------------------------------

    /// The profile a chat uses (`None` = the next new chat) and where it comes from.
    pub fn profile_for(
        &self,
        chat: Option<&str>,
        settings: &Settings,
    ) -> (ProfileId, &'static str) {
        let s = self.lock();
        let own = match chat {
            Some(id) => s.chats.get(id).copied(),
            None => s.next_chat,
        };
        match own {
            Some(p) => (p, "chat"),
            None => (default_profile(settings), "default"),
        }
    }

    pub fn mode_for(&self, chat: Option<&str>, settings: &Settings) -> Mode {
        let session = self.lock();
        match chat {
            Some(id) if session.bypass.contains(id) => Mode::Bypass,
            Some(id) => Mode::for_chat(settings, id),
            None => session
                .next_mode
                .unwrap_or_else(|| Mode::default_for(settings)),
        }
    }

    pub(super) fn mode_is_overridden(&self, chat: Option<&str>, settings: &Settings) -> bool {
        let session = self.lock();
        match chat {
            Some(id) => session.bypass.contains(id) || Mode::chat_override(settings, id).is_some(),
            None => session.next_mode.is_some(),
        }
    }

    pub(super) fn apply_mode(&self, chat: Option<&str>, mode: Option<Mode>) {
        let mut session = self.lock();
        match chat {
            Some(id) if mode == Some(Mode::Bypass) => {
                session.bypass.insert(id.to_owned());
            }
            Some(id) => {
                session.bypass.remove(id);
            }
            None => session.next_mode = mode,
        }
    }

    pub fn take_next_mode(&self) -> Option<Mode> {
        self.lock().next_mode.take()
    }

    pub fn adopt_mode(
        &self,
        store: &observatory_chats::SettingsStore,
        id: &str,
    ) -> Result<(), String> {
        if let Some(mode) = self.take_next_mode() {
            store
                .update(|s| mode.save_chat(s, id))
                .map_err(|e| e.to_string())?;
            self.apply_mode(Some(id), Some(mode));
        }
        Ok(())
    }

    /// The state a decision for `chat` uses, from `settings` as read now. Without settings
    /// (the file could not be read) everything is denied.
    pub fn state_for(&self, chat: Option<&str>, settings: Option<&Settings>) -> PolicyState {
        let Some(settings) = settings else {
            return PolicyState::default();
        };
        let (profile, _) = self.profile_for(chat, settings);
        let stored: Vec<String> = settings
            .allowed_folders()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let approvals = match chat {
            Some(id) => self
                .lock()
                .approvals
                .iter()
                .filter(|a| a.chat == id)
                .cloned()
                .collect(),
            None => Vec::new(),
        };
        PolicyState {
            profile: Some(profile),
            workspace: usable_folders(&stored),
            ask_first: settings.ask_before_lookup(),
            rules: saved_rules(settings),
            approvals,
            mode: self.mode_for(chat, settings),
            plugins: self.plugins_for(chat),
            proposals: crate::memory::settings::read(settings).propose,
            remote: None,
            edit_approval: match EditApproval::from_settings(settings) {
                EditApproval::OncePerTask => EditApproval::OncePerTask,
                _ => EditApproval::AskEach,
            },
        }
    }

    /// Sets a chat's own profile (`None` = the next new chat). The caller has checked that it
    /// is a lowering, or redeemed a raise token for it.
    fn set_profile(&self, chat: Option<&str>, profile: ProfileId) {
        let mut s = self.lock();
        match chat {
            Some(id) => {
                s.chats.insert(id.to_owned(), profile);
            }
            None => s.next_chat = Some(profile),
        }
    }

    /// Sets a profile that grants nothing more than the current one. Err for a raise.
    pub fn lower_profile(
        &self,
        chat: Option<&str>,
        to: ProfileId,
        settings: &Settings,
    ) -> Result<(), String> {
        let (now, _) = self.profile_for(chat, settings);
        if now.is_raise_to(to) {
            return Err(format!(
                "{} grants more than {}, so it needs your confirmation.",
                to.label(),
                now.label()
            ));
        }
        self.set_profile(chat, to);
        Ok(())
    }

    /// Applies a raised profile after its token was redeemed.
    pub fn apply_raised_profile(&self, chat: Option<&str>, to: ProfileId) {
        self.set_profile(chat, to);
    }

    /// The new chat `id` takes the profile chosen for "the next new chat", if any.
    pub fn adopt_next_chat(&self, id: &str) {
        let mut s = self.lock();
        if let Some(p) = s.next_chat.take() {
            s.chats.insert(id.to_owned(), p);
        }
        let plugins = std::mem::take(&mut s.next_plugins);
        if !plugins.is_empty() {
            s.plugins.insert(id.to_owned(), plugins);
        }
    }

    // ---- plug-ins (D20) -------------------------------------------------------------------

    /// The plug-ins switched on in a chat (`None` = the next new chat). None unless you
    /// switched them on this session.
    pub fn plugins_for(&self, chat: Option<&str>) -> Vec<String> {
        let s = self.lock();
        match chat {
            Some(id) => s.plugins.get(id).cloned().unwrap_or_default(),
            None => s.next_plugins.clone(),
        }
    }

    pub fn set_plugin(&self, chat: Option<&str>, plugin: &str, on: bool) {
        let mut s = self.lock();
        let list = match chat {
            Some(id) => s.plugins.entry(id.to_owned()).or_default(),
            None => &mut s.next_plugins,
        };
        list.retain(|p| p != plugin);
        if on {
            list.push(plugin.to_owned());
        }
        if let Some(id) = chat
            && s.plugins.get(id).is_some_and(Vec::is_empty)
        {
            s.plugins.remove(id);
        }
    }

    /// A removed plug-in is switched off everywhere, so a later one with its id starts off.
    pub fn forget_plugin(&self, plugin: &str) {
        let mut s = self.lock();
        s.next_plugins.retain(|p| p != plugin);
        for list in s.plugins.values_mut() {
            list.retain(|p| p != plugin);
        }
        s.plugins.retain(|_, list| !list.is_empty());
    }

    /// A deleted chat's profile and approvals go with it.
    pub fn forget_chat(&self, id: &str) {
        let mut s = self.lock();
        s.chats.remove(id);
        s.plugins.remove(id);
        s.bypass.remove(id);
        s.approvals.retain(|a| a.chat != id);
    }

    /// Every chat was deleted.
    pub fn forget_all_chats(&self) {
        let mut s = self.lock();
        s.chats.clear();
        s.plugins.clear();
        s.bypass.clear();
        s.approvals.clear();
    }

    // ---- approvals ------------------------------------------------------------------------

    /// "Allow for this chat": the ask card's answer, for this session. One approval per
    /// folder, so it never covers a folder the call did not touch.
    pub fn approve_for_chat(
        &self,
        chat: &str,
        capability: Capability,
        tool: &str,
        folders: &[String],
    ) {
        let mut s = self.lock();
        for f in folders {
            let a = Approval {
                chat: chat.to_owned(),
                capability,
                scope: Scope::folder(f.as_str()),
                tool: tool.to_owned(),
            };
            if !s.approvals.contains(&a) {
                s.approvals.push(a);
            }
        }
    }

    /// Removes this chat's session approvals (the page's "Forget for this chat").
    pub fn clear_approvals(&self, chat: &str) -> usize {
        let mut s = self.lock();
        let before = s.approvals.len();
        s.approvals.retain(|a| a.chat != chat);
        before - s.approvals.len()
    }

    /// S15: the conversation shown in `chat` changed to another branch. What was allowed in the
    /// other one ends here: "Allow for this chat" approvals and Bypass (the chat's saved mode,
    /// Manual, applies again). Returns whether there were approvals, and whether Bypass was on.
    pub fn leave_branch(&self, chat: &str) -> (bool, bool) {
        let mut s = self.lock();
        let before = s.approvals.len();
        s.approvals.retain(|a| a.chat != chat);
        (s.approvals.len() != before, s.bypass.remove(chat))
    }

    pub fn approvals_for(&self, chat: &str) -> Vec<Approval> {
        self.lock()
            .approvals
            .iter()
            .filter(|a| a.chat == chat)
            .cloned()
            .collect()
    }

    // ---- raising --------------------------------------------------------------------------

    /// Why raising is impossible right now (no native dialog), or `None`.
    pub fn confirm_note(&self) -> Option<&'static str> {
        self.confirmer.unavailable()
    }

    /// Shows the native confirmation for `action`; on yes, issues a one-time token bound to it.
    pub fn request_raise(&self, action: &RaiseAction) -> Result<RaiseToken, String> {
        // One confirmation at a time. A second request while one is open is refused at once
        // (never queued, so no dialog appears later for a request the owner has forgotten).
        let _open = match self.dialog.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => return Err(DIALOG_BUSY.to_owned()),
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        };
        match self.confirmer.confirm(&action.prompt()) {
            Confirmation::Confirmed => {
                let id = self.next_token.fetch_add(1, Ordering::SeqCst);
                let binding = action.binding();
                self.lock().tokens.insert(id, binding.clone());
                Ok(RaiseToken { id, binding })
            }
            Confirmation::Declined => Err(NOT_CONFIRMED.to_owned()),
            Confirmation::Unavailable(why) => Err(why),
        }
    }

    /// Consumes `token` for `action`. Err when it was issued for another action or was used.
    pub fn redeem(&self, token: RaiseToken, action: &RaiseAction) -> Result<(), String> {
        let issued = self.lock().tokens.remove(&token.id);
        match issued {
            Some(binding) if binding == token.binding && binding == action.binding() => Ok(()),
            Some(_) => Err(
                "That confirmation was for a different change, so nothing was changed.".to_owned(),
            ),
            None => Err("That confirmation was already used, so nothing was changed.".to_owned()),
        }
    }

    /// The whole raise: confirm natively, redeem the token for the same action, then apply.
    pub fn raise<T>(
        &self,
        action: &RaiseAction,
        apply: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let token = self.request_raise(action)?;
        self.redeem(token, action)?;
        apply()
    }
}

/// The profiles for the page: each with its words, what it grants and whether it can be
/// chosen (with the reason when not).
pub fn profiles_json() -> Value {
    Value::Array(
        super::model::ALL_PROFILES
            .into_iter()
            .map(|p| {
                let available = p.available();
                json!({
                    "id": p.id(),
                    "label": p.label(),
                    "summary": p.summary(),
                    "grants": p.grants().iter().map(|c| c.id()).collect::<Vec<_>>(),
                    "available": available.is_ok(),
                    "reason": available.err(),
                })
            })
            .collect(),
    )
}

/// One decision as stored in the request record (no file contents: the tool, the rule, the
/// scope folders and the limits).
pub fn verdict_json(v: &Verdict, extra: &[(&str, Value)]) -> Value {
    let mut o = serde_json::Map::new();
    o.insert("decision".into(), Value::from(v.decision.id()));
    o.insert("rule".into(), Value::from(v.rule));
    o.insert("reason".into(), Value::from(v.reason.clone()));
    o.insert("profile".into(), Value::from(v.profile.id()));
    o.insert(
        "capability".into(),
        v.capability.map_or(Value::Null, |c| Value::from(c.id())),
    );
    o.insert("scope".into(), json!(v.scope));
    for (k, val) in extra {
        o.insert((*k).into(), val.clone());
    }
    Value::Object(o)
}
