use observatory_chats::{JsonObject, JsonValue, Settings};
use serde_json::{Value, json};
use std::path::Path;

pub const MODE_KEY: &str = "permissionMode";
pub const CHAT_MODES_KEY: &str = "chatPermissionModes";
pub const TRUST_KEY: &str = "trustedTestProjects";
/// Projects whose trust ended because a model on another computer changed files in them.
/// Only the wording of the next ask uses it: the trust itself is already gone.
pub const REMOTE_CHANGED_KEY: &str = "projectsChangedRemotely";
/// Projects that lost a saved command approval (`commandRules`) for the same reason, kept
/// apart from trust so the next ask says "since you allowed it", not "since you trusted it".
/// Only the wording of the next ask uses it: the approvals themselves are already gone.
pub const APPROVAL_CHANGED_KEY: &str = "commandApprovalsChangedRemotely";
/// H9: counts changes and commands from another computer. A decision that waited (a trust or
/// command card) compares it with the count it saw, so an older card cannot save trust or
/// clear a note after code may have changed.
pub const GENERATION_KEY: &str = "remoteChangeGeneration";
/// H9: the workspace folders a model on another computer may have changed. Folder separation
/// does not prove one project cannot run another's code, so every project in them is noted,
/// trusted or not. Only the wording of the next ask uses it.
pub const FOLDERS_CHANGED_KEY: &str = "foldersChangedRemotely";
/// Projects approved here again (trusted, or a command allowed) since the last remote change,
/// so their next ask no longer says files may have changed.
pub const CHECKED_KEY: &str = "projectsCheckedSinceRemoteChange";
/// Remote changes and commands that started and have not finished. Trust is ended before and
/// again after each one; a crash in between leaves the entry, and launch ends trust again.
pub const IN_PROGRESS_KEY: &str = "remoteChangesInProgress";
/// H9: the remote change count each trust entry and saved command approval was given at
/// (`{"trust:<entry>" | "rule:<rule>": count}`). A grant given before the latest change from
/// another computer needs approving again, wherever its project is: in the workspace, in a
/// folder added back later, on a drive that is unplugged, or brought back by a restore. A
/// grant with no count was given at 0, so nothing changes for anyone who never used another
/// computer.
pub const GRANTS_KEY: &str = "approvalGenerations";
/// Why trust or a command approval cannot be saved while another computer's step runs.
pub const REMOTE_STEP_RUNNING: &str =
    "A change or command from another computer is still running. Try again when it has finished.";

/// F5: held while a change or command from another computer is recorded as starting or
/// finishing (the change count rises), and while a program approved here is checked and
/// started. A launch therefore either sees the change and refuses, or starts before it.
/// Never taken while the settings lock is held.
static LAUNCH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn launch_lock() -> std::sync::MutexGuard<'static, ()> {
    LAUNCH_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// F5: whether a program approved under change count `approved` may start now: no change
/// from another computer since, and (for a program started here) none still running.
pub fn launch_still_approved(
    settings: &Settings,
    approved: Option<u64>,
    local: bool,
) -> Result<(), &'static str> {
    if local && remote_step_running(settings) {
        return Err(REMOTE_STEP_RUNNING);
    }
    if Some(change_generation(settings)) != approved {
        return Err(CHANGED_BEFORE_START);
    }
    Ok(())
}

/// F5: refused at the start of a program because another computer changed something after it
/// was approved.
pub const CHANGED_BEFORE_START: &str = "Files may have changed on another computer after this was approved, so it was not run. Try again for a fresh approval.";

/// What a project had here before another computer changed it (the next ask says which).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteChange {
    /// It was a trusted project (Auto ran its checks without asking).
    Trusted,
    /// It had a saved command approval, and no trust.
    Allowed,
    /// It had neither, but is in a workspace folder another computer may have changed.
    Changed,
}

impl RemoteChange {
    pub fn id(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Allowed => "allowed",
            Self::Changed => "changed",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Manual,
    AcceptEdits,
    Plan,
    Auto,
    Bypass,
}

impl Mode {
    const ALL: [Self; 5] = [
        Self::Manual,
        Self::AcceptEdits,
        Self::Plan,
        Self::Auto,
        Self::Bypass,
    ];

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.id() == id)
    }

    fn stored(value: Option<&JsonValue>) -> Option<Self> {
        value
            .and_then(JsonValue::as_str)
            .and_then(Self::parse)
            .filter(|m| *m != Self::Bypass)
    }

    pub fn default_for(settings: &Settings) -> Self {
        Self::stored(settings.get(MODE_KEY)).unwrap_or_else(|| {
            use super::model::EditApproval;
            if settings.get(MODE_KEY).is_none()
                && EditApproval::from_settings(settings) == EditApproval::AllowInFolder
            {
                Self::AcceptEdits
            } else {
                Self::Manual
            }
        })
    }

    pub fn for_chat(settings: &Settings, chat: &str) -> Self {
        Self::chat_override(settings, chat).unwrap_or_else(|| Self::default_for(settings))
    }

    pub(super) fn chat_override(settings: &Settings, chat: &str) -> Option<Self> {
        let value = settings
            .get(CHAT_MODES_KEY)
            .and_then(JsonValue::as_object)
            .and_then(|m| m.get(chat));
        Self::stored(value)
    }

    pub fn save_chat(self, settings: &mut Settings, chat: &str) {
        Self::set_chat_override(settings, chat, Some(self));
    }

    pub(super) fn set_chat_override(settings: &mut Settings, chat: &str, mode: Option<Self>) {
        let mut modes = settings
            .get(CHAT_MODES_KEY)
            .and_then(JsonValue::as_object)
            .cloned()
            .unwrap_or_else(JsonObject::new);
        match mode {
            Some(Self::Bypass) => {
                modes.insert(chat, Self::Manual.id());
            }
            Some(mode) => {
                modes.insert(chat, mode.id());
            }
            None => {
                modes.remove(chat);
            }
        }
        settings.set(CHAT_MODES_KEY, modes);
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::AcceptEdits => "accept-edits",
            Self::Plan => "plan",
            Self::Auto => "auto",
            Self::Bypass => "bypass",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => "Manual",
            Self::AcceptEdits => "Accept edits",
            Self::Plan => "Plan",
            Self::Auto => "Auto",
            Self::Bypass => "Bypass permissions",
        }
    }

    /// S15: whether this mode lets the model do less on its own than `other` does.
    pub fn is_stricter_than(self, other: Self) -> bool {
        let rank = |mode| match mode {
            Self::Plan => 0,
            Self::Manual => 1,
            Self::AcceptEdits => 2,
            Self::Auto => 3,
            Self::Bypass => 4,
        };
        rank(self) < rank(other)
    }

    fn summary(self) -> &'static str {
        match self {
            Self::Manual => "Ask before changes and commands unless an approval applies.",
            Self::AcceptEdits => "Apply undoable changes and ask before commands unless approved.",
            Self::Plan => "Inspect the project and propose a plan for approval.",
            Self::Auto => "Apply undoable changes and use permission rules for commands.",
            Self::Bypass => "Skip approval prompts for eligible changes and commands in this chat.",
        }
    }

    pub fn list() -> Vec<Value> {
        Self::ALL.into_iter().enumerate().map(|(i, mode)| {
            json!({"id": mode.id(), "label": mode.label(), "summary": mode.summary(), "key": i + 1})
        }).collect()
    }
}

pub fn trusted_projects(settings: &Settings) -> Vec<String> {
    settings
        .get(TRUST_KEY)
        .and_then(JsonValue::as_array)
        .into_iter()
        .flatten()
        .filter_map(JsonValue::as_str)
        .filter(|p| local_project_path(Path::new(trust_parts(p).1)))
        .map(str::to_owned)
        .collect()
}

#[cfg(windows)]
fn local_project_path(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

#[cfg(not(windows))]
fn local_project_path(path: &Path) -> bool {
    path.is_absolute()
}

fn trust_parts(entry: &str) -> (Option<&str>, &str) {
    if Path::new(entry).is_absolute() {
        return (None, entry);
    }
    entry
        .split_once('|')
        .map_or((None, entry), |(runner, path)| (Some(runner), path))
}

pub fn project_grant(runner: &str, project: &Path) -> String {
    format!("{runner}|{}", project.display())
}

pub fn project_is_trusted(settings: &Settings, runner: &str, project: &Path) -> bool {
    if !local_project_path(project) {
        return false;
    }
    let Ok(project) = project.canonicalize() else {
        return false;
    };
    let key = crate::dev::policy::key(&project);
    trusted_projects(settings).iter().any(|entry| {
        let (saved_runner, path) = trust_parts(entry);
        saved_runner.is_none_or(|saved| saved == runner)
            && grant_is_current(settings, &trust_grant_key(entry))
            && Path::new(path)
                .canonicalize()
                .is_ok_and(|saved| crate::dev::policy::key(&saved) == key)
    })
}

fn trust_grant_key(entry: &str) -> String {
    format!("trust:{entry}")
}

fn rule_grant_key(rule: &crate::dev::commands::Rule) -> String {
    format!("rule:{}", serde_json::to_string(rule).unwrap_or_default())
}

/// The remote change count a grant was given at (0 when it has none, see [`GRANTS_KEY`]).
fn grant_generation(settings: &Settings, key: &str) -> u64 {
    settings
        .get(GRANTS_KEY)
        .and_then(JsonValue::as_object)
        .and_then(|grants| grants.get(key))
        .and_then(JsonValue::as_u64)
        .unwrap_or(0)
}

/// Whether a grant was given since the latest change from another computer.
fn grant_is_current(settings: &Settings, key: &str) -> bool {
    grant_generation(settings, key) >= change_generation(settings)
}

/// Whether a saved command approval was given since the latest change from another computer.
pub fn rule_is_current(settings: &Settings, rule: &crate::dev::commands::Rule) -> bool {
    grant_is_current(settings, &rule_grant_key(rule))
}

/// Records the current remote change count for `keys`, and drops counts for grants that are
/// no longer saved.
fn tag_grants(settings: &mut Settings, keys: &[String]) {
    let generation = change_generation(settings);
    let mut live: Vec<String> = trusted_projects(settings)
        .iter()
        .map(|entry| trust_grant_key(entry))
        .collect();
    live.extend(
        crate::dev::commands::rules(settings)
            .iter()
            .map(rule_grant_key),
    );
    let mut grants = JsonObject::new();
    for key in &live {
        let count = if keys.contains(key) {
            generation
        } else {
            grant_generation(settings, key)
        };
        if count > 0 {
            grants.insert(key.as_str(), JsonValue::from(json!(count)));
        }
    }
    settings.set(GRANTS_KEY, grants);
}

/// Records new saved command approvals at the current remote change count.
pub fn tag_rules(settings: &mut Settings, rules: &[crate::dev::commands::Rule]) {
    let keys: Vec<String> = rules.iter().map(rule_grant_key).collect();
    tag_grants(settings, &keys);
}

/// H9: trusts `project` for `runner` here, at the current remote change count, and clears its
/// "changed by another computer" notes. An older entry for the same grant is replaced.
pub fn grant_trust(settings: &mut Settings, runner: &str, project: &Path) {
    let entry = project_grant(runner, project);
    let mut projects = trusted_projects(settings);
    projects.retain(|saved| *saved != entry);
    projects.push(entry.clone());
    settings.set(TRUST_KEY, JsonValue::from(json!(projects)));
    tag_grants(settings, &[trust_grant_key(&entry)]);
    clear_remote_change(settings, project);
}

/// Whether a change or command from another computer has started and not finished. Trust and
/// command approvals are not saved meanwhile: the step may still write.
pub fn remote_step_running(settings: &Settings) -> bool {
    !in_progress(settings).is_empty()
}

/// A model on another computer changed files in `folders`, or ran a command that may have.
/// Folder separation does not prove execution independence (a project anywhere, inside the
/// workspace or not, can import these files), so every project loses its trust and every
/// saved command approval (`commandRules`) is removed, wherever the project is (a folder
/// removed from the workspace and added back later, or a drive unplugged for now). The next
/// local run asks again instead of running code that other computer may have planted, and
/// says why. The change count goes up, so a card that was already waiting cannot save trust,
/// and a grant brought back later (a restore) is older than it and asks too. Returns whether
/// any trust or approval was removed.
pub fn forget_trust_after_remote_change(settings: &mut Settings, folders: &[String]) -> bool {
    let mut all = folders.to_vec();
    for folder in workspace_folders(settings) {
        if !all.iter().any(|f| same_project(f, Path::new(&folder))) {
            all.push(folder);
        }
    }
    let generation = change_generation(settings).saturating_add(1);
    settings.set(GENERATION_KEY, JsonValue::from(json!(generation)));
    let mut noted = listed_projects(settings, FOLDERS_CHANGED_KEY);
    for folder in &all {
        if !noted.iter().any(|f| same_project(f, Path::new(folder))) {
            noted.push(folder.clone());
        }
    }
    settings.set(FOLDERS_CHANGED_KEY, JsonValue::from(json!(noted)));
    settings.set(CHECKED_KEY, JsonValue::from(json!([])));
    let trust = forget_project_trust(settings, false);
    let rules = forget_command_rules(settings, false);
    tag_grants(settings, &[]);
    trust || rules
}

/// Ends trust entries and command approvals given before the latest change from another
/// computer (a restore can bring them back), noting their projects as
/// [`forget_trust_after_remote_change`] does. Returns whether any was removed.
pub fn forget_stale_grants(settings: &mut Settings) -> bool {
    let trust = forget_project_trust(settings, true);
    let rules = forget_command_rules(settings, true);
    if trust || rules {
        tag_grants(settings, &[]);
    }
    trust || rules
}

/// The workspace folders the permission engine uses (only the usable ones).
fn workspace_folders(settings: &Settings) -> Vec<String> {
    crate::dev::policy::usable_folders(&crate::settings::service::stored_folders(settings))
}

/// How many changes and commands from another computer have been noted (see [`GENERATION_KEY`]).
pub fn change_generation(settings: &Settings) -> u64 {
    settings
        .get(GENERATION_KEY)
        .and_then(JsonValue::as_u64)
        .unwrap_or(0)
}

/// H9: before a change or command from another computer runs. Ends trust as
/// [`forget_trust_after_remote_change`] does and records the run as in progress. Returns the
/// id to pass to [`end_remote_change`] once it has finished.
pub fn begin_remote_change(settings: &mut Settings, folders: &[String]) -> u64 {
    forget_trust_after_remote_change(settings, folders);
    let id = change_generation(settings);
    let mut running = in_progress(settings);
    running.push(json!({"id": id, "folders": folders}));
    settings.set(IN_PROGRESS_KEY, JsonValue::from(Value::Array(running)));
    id
}

/// H9: after the change or command has finished (or failed). Trust given while it ran is ended
/// again, since the run may have written after it.
pub fn end_remote_change(settings: &mut Settings, id: u64, folders: &[String]) {
    let running: Vec<_> = in_progress(settings)
        .into_iter()
        .filter(|entry| entry["id"].as_u64() != Some(id))
        .collect();
    settings.set(IN_PROGRESS_KEY, JsonValue::from(Value::Array(running)));
    forget_trust_after_remote_change(settings, folders);
}

fn in_progress(settings: &Settings) -> Vec<Value> {
    settings
        .get(IN_PROGRESS_KEY)
        .map(JsonValue::to_serde_json)
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

/// H9: at launch, a remote change or command that never finished (the app closed or crashed
/// while it ran) may have written after trust was given again. End trust once more and clear
/// the record. Returns whether anything was in progress.
pub fn recheck_at_launch(settings: &mut Settings) -> bool {
    let running = in_progress(settings);
    if running.is_empty() {
        return forget_stale_grants(settings);
    }
    let mut folders = Vec::new();
    for entry in &running {
        for folder in entry["folders"].as_array().into_iter().flatten() {
            if let Some(folder) = folder.as_str()
                && !folders.iter().any(|f| f == folder)
            {
                folders.push(folder.to_owned());
            }
        }
    }
    settings.set(IN_PROGRESS_KEY, JsonValue::from(json!([])));
    forget_trust_after_remote_change(settings, &folders);
    true
}

/// [`recheck_at_launch`] on the settings file, writing only when something was in progress.
pub fn recheck_store_at_launch(store: &observatory_chats::SettingsStore) -> Result<(), String> {
    let pending = store
        .get()
        .is_ok_and(|s| !in_progress(&s).is_empty() || forget_stale_grants(&mut s.clone()));
    if !pending {
        return Ok(());
    }
    store
        .update(|s| {
            recheck_at_launch(s);
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The canonical form of `path`, or of its folder when the file itself is gone, so a saved
/// program path that no longer exists still compares with canonical folders.
fn canonical(path: &str) -> std::path::PathBuf {
    let path = Path::new(path);
    path.canonicalize()
        .ok()
        .or_else(|| {
            let parent = path.parent()?.canonicalize().ok()?;
            Some(parent.join(path.file_name()?))
        })
        .unwrap_or_else(|| path.into())
}

fn canonical_folders(folders: &[String]) -> Vec<std::path::PathBuf> {
    folders.iter().map(|f| canonical(f)).collect()
}

fn near(path: &str, touched: &[std::path::PathBuf]) -> bool {
    let path = canonical(path);
    touched.iter().any(|folder| {
        crate::dev::policy::is_within(&path, folder) || crate::dev::policy::is_within(folder, &path)
    })
}

/// Drops saved command approvals (all of them, or with `only_stale` those given before the
/// latest remote change) and notes their projects, so the next local run asks and says why.
/// Entries that do not parse are ignored elsewhere and kept.
fn forget_command_rules(settings: &mut Settings, only_stale: bool) -> bool {
    let Some(saved) = settings
        .get(crate::dev::commands::RULES)
        .and_then(JsonValue::as_array)
        .cloned()
    else {
        return false;
    };
    let mut changed = listed_projects(settings, APPROVAL_CHANGED_KEY);
    let mut kept = Vec::new();
    let mut hit = false;
    for entry in saved {
        let rule = serde_json::from_value::<crate::dev::commands::Rule>(entry.to_serde_json());
        match rule {
            Ok(rule) if !only_stale || !rule_is_current(settings, &rule) => {
                hit = true;
                if !changed
                    .iter()
                    .any(|p| same_project(p, Path::new(&rule.project)))
                {
                    changed.push(rule.project);
                }
            }
            _ => kept.push(entry),
        }
    }
    if hit {
        settings.set(crate::dev::commands::RULES, JsonValue::Array(kept));
        settings.set(APPROVAL_CHANGED_KEY, JsonValue::from(json!(changed)));
    }
    hit
}

/// Ends project trust (all of it, or with `only_stale` what was given before the latest remote
/// change) and notes the projects, so the next Auto run asks and says why.
fn forget_project_trust(settings: &mut Settings, only_stale: bool) -> bool {
    let mut kept = Vec::new();
    let mut changed = remote_changed_projects(settings);
    let mut hit = false;
    for entry in trusted_projects(settings) {
        if only_stale && grant_is_current(settings, &trust_grant_key(&entry)) {
            kept.push(entry);
            continue;
        }
        hit = true;
        let path = trust_parts(&entry).1;
        if !changed.iter().any(|p| p == path) {
            changed.push(path.to_owned());
        }
    }
    if hit {
        settings.set(TRUST_KEY, JsonValue::from(json!(kept)));
        settings.set(REMOTE_CHANGED_KEY, JsonValue::from(json!(changed)));
    }
    hit
}

pub fn remote_changed_projects(settings: &Settings) -> Vec<String> {
    listed_projects(settings, REMOTE_CHANGED_KEY)
}

fn listed_projects(settings: &Settings, key: &str) -> Vec<String> {
    settings
        .get(key)
        .and_then(JsonValue::as_array)
        .into_iter()
        .flatten()
        .filter_map(JsonValue::as_str)
        .map(str::to_owned)
        .collect()
}

fn same_project(saved: &str, project: &Path) -> bool {
    let key = |p: &Path| crate::dev::policy::key(&p.canonicalize().unwrap_or_else(|_| p.into()));
    key(Path::new(saved)) == key(project)
}

/// Whether another computer changed this project since it was last trusted here (its trust
/// ended, or a trust entry for it is older than the latest remote change).
pub fn changed_remotely(settings: &Settings, project: &Path) -> bool {
    remote_changed_projects(settings)
        .iter()
        .any(|saved| same_project(saved, project))
        || trusted_projects(settings).iter().any(|entry| {
            !grant_is_current(settings, &trust_grant_key(entry))
                && same_project(trust_parts(entry).1, project)
        })
}

/// What `project` had here before another computer changed it, if it changed since:
/// trust wins when both apply.
pub fn remote_change(settings: &Settings, project: &Path) -> Option<RemoteChange> {
    if changed_remotely(settings, project) {
        Some(RemoteChange::Trusted)
    } else if listed_projects(settings, APPROVAL_CHANGED_KEY)
        .iter()
        .any(|saved| same_project(saved, project))
        || crate::dev::commands::rules(settings)
            .iter()
            .any(|rule| !rule_is_current(settings, rule) && same_project(&rule.project, project))
    {
        Some(RemoteChange::Allowed)
    } else {
        let checked = listed_projects(settings, CHECKED_KEY)
            .iter()
            .any(|saved| same_project(saved, project));
        let folders = canonical_folders(&listed_projects(settings, FOLDERS_CHANGED_KEY));
        (!checked && near(&project.to_string_lossy(), &folders)).then_some(RemoteChange::Changed)
    }
}

/// H9: the note a command card shows about another computer's changes, and the folder it was
/// looked up for: the project the command checks (its folder, for a plain command), or the
/// workspace folder when only a saved approval there ended. Allow once marks that folder as
/// checked, not the whole workspace folder, so one command cannot clear the note for the other
/// projects there.
pub fn command_note(
    settings: &Settings,
    folder: &Path,
    root: &Path,
) -> Option<(RemoteChange, std::path::PathBuf)> {
    remote_change(settings, folder)
        .map(|note| (note, folder.to_path_buf()))
        .or_else(|| {
            (remote_change(settings, root) == Some(RemoteChange::Allowed))
                .then(|| (RemoteChange::Allowed, root.to_path_buf()))
        })
}

/// The settings that record changes from another computer. A backup restore must not roll
/// them back, or trust and approvals given before a change would count as given after it.
const REMOTE_STATE_KEYS: [&str; 6] = [
    GENERATION_KEY,
    IN_PROGRESS_KEY,
    FOLDERS_CHANGED_KEY,
    REMOTE_CHANGED_KEY,
    APPROVAL_CHANGED_KEY,
    CHECKED_KEY,
];

/// H9: the record of changes from another computer in `settings`, for [`carry_remote_state`].
pub fn remote_state(settings: &Settings) -> Value {
    let mut state = serde_json::Map::new();
    for key in REMOTE_STATE_KEYS {
        if let Some(value) = settings.get(key) {
            state.insert(key.to_owned(), value.to_serde_json());
        }
    }
    Value::Object(state)
}

/// H9: after a restore, keeps the record from before it: the higher change count (with the
/// checks made under it), every step still in progress and every note.
pub fn carry_remote_state(settings: &mut Settings, before: &Value) {
    let earlier = before[GENERATION_KEY].as_u64().unwrap_or(0);
    if earlier > change_generation(settings) {
        settings.set(GENERATION_KEY, JsonValue::from(json!(earlier)));
        settings.set(
            CHECKED_KEY,
            JsonValue::from(
                before[CHECKED_KEY]
                    .as_array()
                    .cloned()
                    .map_or(json!([]), Value::Array),
            ),
        );
    }
    let mut running = in_progress(settings);
    let mut added = false;
    for entry in before[IN_PROGRESS_KEY].as_array().into_iter().flatten() {
        if !running.contains(entry) {
            running.push(entry.clone());
            added = true;
        }
    }
    if added {
        settings.set(IN_PROGRESS_KEY, JsonValue::from(Value::Array(running)));
    }
    for key in [
        FOLDERS_CHANGED_KEY,
        REMOTE_CHANGED_KEY,
        APPROVAL_CHANGED_KEY,
    ] {
        let mut list = listed_projects(settings, key);
        let mut added = false;
        for path in before[key].as_array().into_iter().flatten() {
            if let Some(path) = path.as_str()
                && !list.iter().any(|p| p == path)
            {
                list.push(path.to_owned());
                added = true;
            }
        }
        if added {
            settings.set(key, JsonValue::from(json!(list)));
        }
    }
}

/// Notes that `project` was approved here again since the last remote change.
fn mark_checked(settings: &mut Settings, project: &Path) {
    let mut checked = listed_projects(settings, CHECKED_KEY);
    if checked.iter().any(|saved| same_project(saved, project)) {
        return;
    }
    checked.push(project.to_string_lossy().into_owned());
    settings.set(CHECKED_KEY, JsonValue::from(json!(checked)));
}

fn clear_listed(settings: &mut Settings, key: &str, project: &Path) {
    let all = listed_projects(settings, key);
    if all.iter().any(|saved| same_project(saved, project)) {
        let rest: Vec<_> = all
            .into_iter()
            .filter(|saved| !same_project(saved, project))
            .collect();
        settings.set(key, JsonValue::from(json!(rest)));
    }
}

/// Trusting the project again here clears its "changed by another computer" notes.
pub fn clear_remote_change(settings: &mut Settings, project: &Path) {
    clear_listed(settings, REMOTE_CHANGED_KEY, project);
    clear_listed(settings, APPROVAL_CHANGED_KEY, project);
    mark_checked(settings, project);
}

/// Allowing a command here again (once, or a new saved approval) clears the approval note.
/// The trust note stays: it still gates Auto until the project is trusted again.
pub fn clear_approval_change(settings: &mut Settings, project: &Path) {
    clear_listed(settings, APPROVAL_CHANGED_KEY, project);
    mark_checked(settings, project);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::confirm::NoDialog;
    use crate::permissions::engine::PermissionEngine;
    use std::sync::Arc;

    #[test]
    fn h4_permission_override_removal_restores_inheritance_and_clears_bypass() {
        let mut settings = Settings::default();
        let engine = PermissionEngine::new(Arc::new(NoDialog));
        settings.set(MODE_KEY, "auto");
        Mode::Bypass.save_chat(&mut settings, "one");
        engine.apply_mode(Some("one"), Some(Mode::Bypass));
        assert_eq!(engine.mode_for(Some("one"), &settings), Mode::Bypass);
        Mode::set_chat_override(&mut settings, "one", None);
        engine.apply_mode(Some("one"), None);
        assert!(!engine.mode_is_overridden(Some("one"), &settings));
        assert_eq!(engine.mode_for(Some("one"), &settings), Mode::Auto);

        engine.apply_mode(None, Some(Mode::Plan));
        assert!(engine.mode_is_overridden(None, &settings));
        engine.apply_mode(None, None);
        assert!(!engine.mode_is_overridden(None, &settings));
        assert_eq!(engine.mode_for(None, &settings), Mode::Auto);
        settings.set(MODE_KEY, Mode::Manual.id());
        assert_eq!(engine.mode_for(Some("one"), &settings), Mode::Manual);
        assert_eq!(engine.mode_for(None, &settings), Mode::Manual);
    }

    #[test]
    fn migration_and_restart_cannot_create_bypass_authority() {
        let mut settings = Settings::default();
        assert_eq!(Mode::default_for(&settings), Mode::Manual);
        settings.set(super::super::model::EDIT_APPROVAL_KEY, "allowInFolder");
        assert_eq!(Mode::default_for(&settings), Mode::AcceptEdits);
        settings.set(MODE_KEY, "auto");
        Mode::Bypass.save_chat(&mut settings, "one");
        assert_eq!(Mode::for_chat(&settings, "one"), Mode::Manual);
        assert_eq!(Mode::for_chat(&settings, "two"), Mode::Auto);
        let engine = PermissionEngine::new(Arc::new(NoDialog));
        assert_eq!(engine.mode_for(Some("one"), &settings), Mode::Manual);
        settings.set(MODE_KEY, "bypass");
        assert_eq!(Mode::default_for(&settings), Mode::Manual);
    }
}
