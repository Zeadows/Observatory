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

/// What a project had here before another computer changed it (the next ask says which).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteChange {
    /// It was a trusted project (Auto ran its checks without asking).
    Trusted,
    /// It had a saved command approval, and no trust.
    Allowed,
}

impl RemoteChange {
    pub fn id(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Allowed => "allowed",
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
            && Path::new(path)
                .canonicalize()
                .is_ok_and(|saved| crate::dev::policy::key(&saved) == key)
    })
}

/// A model on another computer changed files in `folders`. Every trusted project inside
/// them (or holding them) loses its trust, so the next local Auto run asks again instead of
/// running code that other computer may have planted. Saved command approvals
/// (`commandRules`) for those projects, or for a program inside the changed folders, are
/// removed for the same reason: any of them could run the changed code. Returns whether
/// anything changed.
pub fn forget_trust_after_remote_change(settings: &mut Settings, folders: &[String]) -> bool {
    let trust = forget_project_trust(settings, folders);
    forget_command_rules(settings, folders) || trust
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

/// Drops the command approvals a remote change could reach and notes their projects, so the
/// next local run asks and says why. Entries that do not parse are ignored elsewhere and kept.
fn forget_command_rules(settings: &mut Settings, folders: &[String]) -> bool {
    let touched = canonical_folders(folders);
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
            Ok(rule) if near(&rule.project, &touched) || near(&rule.executable, &touched) => {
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

fn forget_project_trust(settings: &mut Settings, folders: &[String]) -> bool {
    let touched: Vec<_> = folders
        .iter()
        .map(|f| Path::new(f).canonicalize().unwrap_or_else(|_| f.into()))
        .collect();
    let mut kept = Vec::new();
    let mut changed = remote_changed_projects(settings);
    let mut hit = false;
    for entry in trusted_projects(settings) {
        let path = trust_parts(&entry).1;
        let project = Path::new(path)
            .canonicalize()
            .unwrap_or_else(|_| path.into());
        let near = touched.iter().any(|folder| {
            crate::dev::policy::is_within(&project, folder)
                || crate::dev::policy::is_within(folder, &project)
        });
        if near {
            hit = true;
            if !changed.iter().any(|p| p == path) {
                changed.push(path.to_owned());
            }
        } else {
            kept.push(entry);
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

/// Whether another computer changed this project since it was last trusted here.
pub fn changed_remotely(settings: &Settings, project: &Path) -> bool {
    remote_changed_projects(settings)
        .iter()
        .any(|saved| same_project(saved, project))
}

/// What `project` had here before another computer changed it, if it changed since:
/// trust wins when both apply.
pub fn remote_change(settings: &Settings, project: &Path) -> Option<RemoteChange> {
    if changed_remotely(settings, project) {
        Some(RemoteChange::Trusted)
    } else {
        listed_projects(settings, APPROVAL_CHANGED_KEY)
            .iter()
            .any(|saved| same_project(saved, project))
            .then_some(RemoteChange::Allowed)
    }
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
}

/// Allowing a command here again (once, or a new saved approval) clears the approval note.
/// The trust note stays: it still gates Auto until the project is trusted again.
pub fn clear_approval_change(settings: &mut Settings, project: &Path) {
    clear_listed(settings, APPROVAL_CHANGED_KEY, project);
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
