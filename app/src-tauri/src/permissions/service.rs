//! What the permission commands do, independent of Tauri so it can be tested. Every change
//! comes from the owner's UI through a command; nothing a model, a skill, a file, an import or
//! a web page produces reaches these functions.
//!
//! Raising (a broader profile, a new folder, "always allow", turning "Ask before each lookup"
//! off) goes through [`PermissionEngine::raise`]: a native confirmation, then a one-time token
//! for exactly that action. Lowering applies at once.

use super::confirm::RaiseAction;
use super::engine::{PermissionEngine, default_profile, mode_for, profiles_json};
use super::mode::{self, Mode};
use super::model::{Capability, EDIT_APPROVAL_KEY, EditApproval, ProfileId, Scope};
use super::rules::{self, SavedRule, rules_json};
use crate::chat::service::ChatService;
use crate::dev::policy::check_folder_to_allow;
use crate::settings::service::{body_object, only_keys, public_with_refused};
use observatory_chats::{
    ASK_BEFORE_LOOKUP, JsonValue, Settings, SettingsStore, is_valid_chat_id, now_iso,
};
use serde_json::{Value, json};

fn store_error(e: observatory_chats::ChatError) -> String {
    e.to_string()
}

fn check_chat(chat: Option<&str>) -> Result<(), String> {
    match chat {
        Some(id) if !is_valid_chat_id(id) => Err("Invalid chat id".to_owned()),
        _ => Ok(()),
    }
}

fn workspace(settings: &Settings) -> Vec<String> {
    crate::dev::policy::usable_folders(&crate::settings::service::stored_folders(settings))
}

/// The permission state for the page: the profiles (with availability), the default, this
/// chat's profile and approvals, the workspace folders, "Ask before each lookup", the saved
/// rules, whether native confirmation is available, and the settings (for `adopt`).
pub fn state(svc: &ChatService, chat: Option<&str>) -> Result<Value, String> {
    check_chat(chat)?;
    let settings = svc.settings_store().get().map_err(store_error)?;
    Ok(state_json(
        &svc.permissions(),
        chat,
        &settings,
        &svc.settings_store(),
    ))
}

fn state_json(
    engine: &PermissionEngine,
    chat: Option<&str>,
    settings: &Settings,
    store: &SettingsStore,
) -> Value {
    let (profile, source) = engine.profile_for(chat, settings);
    let approvals: Vec<Value> = chat
        .map(|id| engine.approvals_for(id))
        .unwrap_or_default()
        .iter()
        .map(|a| {
            json!({
                "capability": a.capability.id(),
                "tool": a.tool,
                "scope": a.scope.text(),
            })
        })
        .collect();
    json!({
        "profiles": profiles_json(),
        "permissionModes": Mode::list(),
        "defaultPermissionMode": Mode::default_for(settings).id(),
        "trustedTestProjects": mode::trusted_projects(settings),
        "defaultProfile": default_profile(settings).id(),
        "chat": {
            "id": chat,
            "profile": profile.id(),
            "permissionMode": engine.mode_for(chat, settings).id(),
            "permissionModeOverridden": engine.mode_is_overridden(chat, settings),
            "source": source,
            "approvals": approvals,
        },
        "workspace": workspace(settings),
        "askFirst": settings.ask_before_lookup(),
        // H2: how changes are approved, and the choices with their words.
        "editApproval": EditApproval::from_settings(settings).id(),
        "editApprovals": super::model::ALL_EDIT_APPROVALS
            .iter()
            .map(|a| json!({ "id": a.id(), "label": a.label(), "summary": a.summary() }))
            .collect::<Vec<_>>(),
        "rules": rules_json(&rules::saved_rules(settings)),
        "confirm": {
            "available": engine.confirm_note().is_none(),
            "note": engine.confirm_note(),
        },
        "settings": crate::settings::service::public_for_store(store, settings),
    })
}

fn parse_profile(id: &str) -> Result<ProfileId, String> {
    let p = ProfileId::parse(id).ok_or_else(|| format!("Unknown profile: {id}"))?;
    p.available()
        .map_err(|why| format!("{} can't be chosen yet. {why}", p.label()))?;
    Ok(p)
}

/// Sets a chat's profile (`target: "chat"`, `chat: None` = the next new chat) or the default
/// for chats without their own (`target: "default"`).
pub fn set_profile(
    svc: &ChatService,
    chat: Option<&str>,
    profile: &str,
    target: &str,
) -> Result<Value, String> {
    check_chat(chat)?;
    let to = parse_profile(profile)?;
    let engine = svc.permissions();
    let store = svc.settings_store();
    let settings = store.get().map_err(store_error)?;
    match target {
        "chat" => {
            let title = match chat {
                Some(id) => svc
                    .chat_title(id)?
                    .ok_or_else(|| crate::chat::service::NOT_FOUND.to_owned())?,
                None => "New chat".to_owned(),
            };
            let (now, _) = engine.profile_for(chat, &settings);
            if now.is_raise_to(to) {
                let action = RaiseAction::ChatProfile {
                    chat: chat.map(str::to_owned),
                    title,
                    profile: to,
                    workspace: workspace(&settings),
                };
                engine.raise(&action, || {
                    engine.apply_raised_profile(chat, to);
                    Ok(())
                })?;
            } else {
                engine.lower_profile(chat, to, &settings)?;
                // Lowering also ends this chat's "Allow for this chat" approvals.
                if let Some(id) = chat {
                    engine.clear_approvals(id);
                }
            }
        }
        "default" => {
            let mode =
                mode_for(to).ok_or_else(|| format!("{} can't be chosen yet.", to.label()))?;
            let now = default_profile(&settings);
            let save = || {
                store
                    .update(|s| s.set("mode", mode))
                    .map(|_| ())
                    .map_err(store_error)
            };
            if now.is_raise_to(to) {
                let action = RaiseAction::DefaultProfile {
                    profile: to,
                    workspace: workspace(&settings),
                };
                engine.raise(&action, save)?;
            } else {
                save()?;
            }
        }
        other => return Err(format!("Unknown target: {other}")),
    }
    state(svc, chat)
}

/// "Ask before each lookup": on is a lowering; off is a raise (native confirmation).
pub fn set_ask(svc: &ChatService, ask: bool, chat: Option<&str>) -> Result<Value, String> {
    check_chat(chat)?;
    let store = svc.settings_store();
    let current = store.get().map_err(store_error)?.ask_before_lookup();
    let save = || {
        store
            .update(|s| s.set(ASK_BEFORE_LOOKUP, ask))
            .map(|_| ())
            .map_err(store_error)
    };
    if current && !ask {
        svc.permissions().raise(&RaiseAction::StopAsking, save)?;
    } else if current != ask {
        save()?;
    }
    state(svc, chat)
}

/// H2: how changes are approved. Asking more applies at once; asking less is a raise (native
/// confirmation). "Reset" sets the default, "Ask before each edit", which is never a raise.
pub fn set_edit_approval(
    svc: &ChatService,
    approval: &str,
    chat: Option<&str>,
) -> Result<Value, String> {
    check_chat(chat)?;
    let to = EditApproval::parse(approval).ok_or_else(|| {
        format!(
            "Unknown edit approval: {}",
            approval.chars().take(40).collect::<String>()
        )
    })?;
    let store = svc.settings_store();
    let now = EditApproval::from_settings(&store.get().map_err(store_error)?);
    let save = || {
        store
            .update(|s| s.set(EDIT_APPROVAL_KEY, to.id()))
            .map(|_| ())
            .map_err(store_error)
    };
    if now.is_raise_to(to) {
        svc.permissions()
            .raise(&RaiseAction::EditApproval { to }, save)?;
    } else if now != to {
        save()?;
    }
    state(svc, chat)
}

/// Removes one saved rule. Removing an ask or deny needs native confirmation.
pub fn remove_rule(svc: &ChatService, rule: &Value, chat: Option<&str>) -> Result<Value, String> {
    check_chat(chat)?;
    let rule = SavedRule::from_json(rule).ok_or_else(|| "That rule is not valid".to_owned())?;
    change_rules(svc, Some(&rule))?;
    state(svc, chat)
}

fn change_rules(svc: &ChatService, remove: Option<&SavedRule>) -> Result<(), String> {
    let store = svc.settings_store();
    let expected = rules::saved_rules(&store.get().map_err(store_error)?);
    if remove.is_some_and(|r| !expected.iter().any(|entry| entry.same_target(r))) {
        return Err("That saved permission was already gone.".into());
    }
    let restrictions: Vec<_> = expected
        .iter()
        .filter(|r| r.removal_raises_access() && remove.is_none_or(|entry| entry.same_target(r)))
        .map(SavedRule::description)
        .collect();
    let apply = || {
        let mut applied = false;
        store
            .update(|s| {
                if rules::saved_rules(s) != expected {
                    return;
                }
                match remove {
                    Some(rule) => {
                        rules::remove_rule(s, rule);
                    }
                    None => {
                        rules::reset_rules(s);
                    }
                }
                applied = true;
            })
            .map_err(store_error)?;
        if !applied {
            return Err("Saved permissions changed. Review them and try again.".into());
        }
        Ok(())
    };
    if restrictions.is_empty() {
        apply()
    } else {
        svc.permissions().raise(
            &RaiseAction::RemoveRestrictions {
                rules: restrictions,
            },
            apply,
        )
    }
}

/// Removes every saved rule (Reset all), confirming any restrictions in the list.
pub fn reset_rules(svc: &ChatService, chat: Option<&str>) -> Result<Value, String> {
    check_chat(chat)?;
    change_rules(svc, None)?;
    state(svc, chat)
}

/// `dev_folder_add`: a new workspace folder is a raise. The folder is checked first (so the
/// dialog names its real path, and a refused one never asks), then confirmed natively, then
/// added by [`crate::dev::service::folder_add`].
pub fn add_folder(
    engine: &PermissionEngine,
    settings: &SettingsStore,
    body: &Value,
) -> Result<Value, String> {
    let o = body_object(body)?;
    only_keys(o, &["path"])?;
    let input = o.get("path").and_then(Value::as_str).unwrap_or_default();
    let folder = check_folder_to_allow(input)?;
    let current = settings.get().map_err(store_error)?;
    let stored = current.allowed_folders();
    let already = stored
        .iter()
        .any(|f| crate::dev::policy::same_folder_text(f, &folder));
    if already {
        // Nothing widens: no dialog.
        return crate::dev::service::folder_add(settings, body);
    }
    if stored.len() >= crate::dev::service::MAX_FOLDERS {
        return Err(format!(
            "Up to {} folders.",
            crate::dev::service::MAX_FOLDERS
        ));
    }
    let action = RaiseAction::AddFolder {
        folder: folder.clone(),
    };
    engine.raise(&action, || {
        crate::dev::service::folder_add(settings, &json!({ "path": folder }))
    })
}

/// The ask card's "Always for this folder": saves an allow rule for `tool` in `folder` after
/// the native confirmation.
pub fn save_always(
    engine: &PermissionEngine,
    settings: &SettingsStore,
    tool: &str,
    folder: &str,
) -> Result<(), String> {
    let action = RaiseAction::AlwaysAllow {
        capability: Capability::Read,
        tool: tool.to_owned(),
        scope: Scope::folder(folder),
    };
    engine.raise(&action, || {
        let mut result = Ok(());
        settings
            .update(|s| {
                result = rules::add_rule(
                    s,
                    SavedRule {
                        effect: super::model::Decision::Allow,
                        capability: Capability::Read,
                        tool: tool.to_owned(),
                        scope: Scope::folder(folder),
                        added_at: now_iso(),
                    },
                );
            })
            .map_err(store_error)?;
        result
    })
}

/// `settings_save` may only keep or lower permissions (03 F4): switching the default to
/// Developer (Coding) or turning "Ask before each lookup" off goes through the permission
/// commands, which ask natively. Returns the refusal for a raising change.
pub fn refuse_raise_in_settings(
    current: &Settings,
    body: &serde_json::Map<String, Value>,
) -> Result<(), String> {
    if body.get("mode").and_then(Value::as_str) == Some("developer")
        && current.mode() != "developer"
    {
        return Err(RAISE_MODE.to_owned());
    }
    if body.get(ASK_BEFORE_LOOKUP) == Some(&Value::Bool(false)) && current.ask_before_lookup() {
        return Err(RAISE_ASK.to_owned());
    }
    // H2: asking less before changes goes through the permission command too.
    if let Some(v) = body.get(EDIT_APPROVAL_KEY) {
        let to = v.as_str().and_then(EditApproval::parse).ok_or_else(|| {
            "Edit approval must be askEach, oncePerTask or allowInFolder.".to_owned()
        })?;
        if EditApproval::from_settings(current).is_raise_to(to) {
            return Err(RAISE_EDITS.to_owned());
        }
    }
    // S8b: starting an unsigned Ollama is a raise too.
    let unsigned = body
        .get(observatory_chats::LOCAL_AI)
        .and_then(|v| v.get(crate::local_ai::ALLOW_UNSIGNED));
    if unsigned == Some(&Value::Bool(true))
        && !current.local_ai_flag(crate::local_ai::ALLOW_UNSIGNED)
    {
        // S9: where the switch doesn't exist (Linux) the plain reason, not "use the switch".
        return Err(
            crate::local_ai::fixed_refusal(crate::local_ai::ALLOW_UNSIGNED, true)
                .unwrap_or_else(|| RAISE_UNSIGNED.to_owned()),
        );
    }
    Ok(())
}

/// S8b: "Allow an unsigned Ollama". On is a raise (native confirmation); off is a lowering.
/// Returns the app's settings.
pub fn set_allow_unsigned_ollama(
    engine: &PermissionEngine,
    settings: &SettingsStore,
    allow: bool,
) -> Result<Value, String> {
    let key = crate::local_ai::ALLOW_UNSIGNED;
    // S9: on Linux there is no signature to waive: refused plainly, before any dialog.
    if let Some(why) = crate::local_ai::fixed_refusal(key, allow) {
        return Err(why);
    }
    let current = settings.get().map_err(store_error)?.local_ai_flag(key);
    let save = || {
        settings
            .update(|s| {
                let mut ai = s.local_ai();
                ai.insert(key, allow);
                s.set(observatory_chats::LOCAL_AI, ai);
            })
            .map(|_| ())
            .map_err(store_error)
    };
    if allow && !current {
        engine.raise(&RaiseAction::AllowUnsignedOllama, save)?;
    } else if allow != current {
        save()?;
    }
    Ok(public_with_refused(&settings.get().map_err(store_error)?))
}

pub const RAISE_MODE: &str = "Switching to Developer mode (Coding) gives the model more access, so it needs your confirmation: use the profile picker.";
pub const RAISE_UNSIGNED: &str = "Allowing an unsigned Ollama lets Observatory start a program it can't confirm is Ollama's, so it needs your confirmation: use the switch in Settings › General › Local AI.";
pub const RAISE_EDITS: &str = "Asking less before file changes gives the model more access, so it needs your confirmation: use Edit approval in Settings › Developer.";
pub const RAISE_ASK: &str = "Turning off “Ask before each lookup” gives the model more access, so it needs your confirmation: use the switch in Settings › Developer.";

/// H9: why a command approval was not saved after a change from another computer.
const CHANGED_MEANWHILE: &str =
    "Files may have changed on another computer meanwhile, so this was not saved. Try again.";

/// Replaces the project command allow-list. New or edited rules need native confirmation.
/// Check the expected list again under the store lock after confirmation to avoid stale edits.
pub fn set_command_rules(
    svc: &ChatService,
    expected: Value,
    value: Value,
) -> Result<Value, String> {
    use crate::dev::commands;
    let expected = commands::check_rules(expected, false)?;
    let next = commands::check_rules(value, true)?;
    let added: Vec<_> = next
        .iter()
        .filter(|r| !expected.contains(r))
        .cloned()
        .collect();
    let store = svc.settings_store();
    // H9: the remote change count when this was asked. What the dialog says about changes
    // from another computer holds for that count only, so a change meanwhile refuses the save.
    let generation = mode::change_generation(&store.get().map_err(store_error)?);
    let save = || {
        let mut saved = Ok(());
        let settings = store
            .update(|s| {
                saved = (|| {
                    if commands::rules(s) != expected {
                        return Err(
                            "Command approvals changed. Reopen Settings and try again.".into()
                        );
                    }
                    if !added.is_empty() && mode::change_generation(s) != generation {
                        return Err(CHANGED_MEANWHILE.into());
                    }
                    if !added.is_empty() && mode::remote_step_running(s) {
                        return Err(mode::REMOTE_STEP_RUNNING.into());
                    }
                    let workspace = svc.permissions().state_for(None, Some(s)).workspace;
                    for rule in &added {
                        commands::resolve_rule(rule, &workspace)?;
                    }
                    s.set(
                        commands::RULES,
                        observatory_chats::JsonValue::from(json!(next)),
                    );
                    mode::tag_rules(s, &added);
                    for rule in &added {
                        mode::clear_approval_change(s, std::path::Path::new(&rule.project));
                    }
                    Ok::<_, String>(())
                })();
            })
            .map_err(store_error)?;
        saved?;
        Ok(crate::settings::service::public_with_refused(&settings))
    };
    match added.as_slice() {
        [] => save(),
        [rule] => {
            let settings = store.get().map_err(store_error)?;
            let workspace = svc.permissions().state_for(None, Some(&settings)).workspace;
            commands::resolve_rule(rule, &workspace)?;
            if mode::change_generation(&settings) != generation {
                return Err(CHANGED_MEANWHILE.into());
            }
            let changed = mode::remote_change(&settings, std::path::Path::new(&rule.project));
            svc.permissions().raise(
                &RaiseAction::CommandRule(rule.clone(), changed.is_some()),
                save,
            )
        }
        _ => Err("Change one command approval at a time.".into()),
    }
}

pub fn set_mode(
    svc: &ChatService,
    chat: Option<&str>,
    id: &str,
    default: bool,
) -> Result<Value, String> {
    check_chat(chat)?;
    let store = svc.settings_store();
    let settings = store.get().map_err(store_error)?;
    let reset = id == "default";
    let mode = if reset {
        if default {
            Mode::Manual
        } else {
            Mode::default_for(&settings)
        }
    } else {
        Mode::parse(id).ok_or("Choose a known permission mode.")?
    };
    if default && mode == Mode::Bypass {
        return Err("Bypass permissions is only available for one chat.".into());
    }
    let engine = svc.permissions();
    let current = if default {
        Mode::default_for(&settings)
    } else {
        engine.mode_for(chat, &settings)
    };
    let save = || {
        if default {
            store
                .update(|s| s.set(mode::MODE_KEY, mode.id()))
                .map_err(store_error)?;
        } else {
            let choice = (!reset).then_some(mode);
            let mut default_changed = false;
            if let Some(chat) = chat {
                store
                    .update(|s| {
                        default_changed = reset && Mode::default_for(s) != mode;
                        if !default_changed {
                            Mode::set_chat_override(s, chat, choice);
                        }
                    })
                    .map_err(store_error)?;
            } else if reset {
                default_changed = Mode::default_for(&store.get().map_err(store_error)?) != mode;
            }
            if default_changed {
                return Err(
                    "The default permission mode changed. Choose Use default again.".into(),
                );
            }
            engine.apply_mode(chat, choice);
        }
        state(svc, chat)
    };
    if !default
        && let Some(chat) = chat
        && svc.chat_title(chat)?.is_none()
    {
        return Err("The chat no longer exists.".into());
    }
    if mode == Mode::Bypass || mode != current && matches!(mode, Mode::AcceptEdits | Mode::Auto) {
        engine.raise(
            &RaiseAction::PermissionMode {
                chat: chat.map(str::to_owned),
                to: mode,
            },
            save,
        )
    } else {
        save()
    }
}

pub fn revoke_test_trust(svc: &ChatService, project: &str) -> Result<Value, String> {
    svc.settings_store()
        .update(|s| {
            let mut projects = mode::trusted_projects(s);
            projects.retain(|p| p != project);
            s.set(mode::TRUST_KEY, JsonValue::from(json!(projects)));
        })
        .map_err(store_error)?;
    // What its commands left in their caches would run in the next ones, trusted again or not.
    // The trust is gone either way, so a failure here isn't one of ending it.
    if let Err(e) = crate::dev::commands::sandbox::clear_caches() {
        crate::applog::info(&format!("ending a project's trust: {e}"));
    }
    state(svc, None)
}
