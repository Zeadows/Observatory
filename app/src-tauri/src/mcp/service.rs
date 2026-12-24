//! Setting plug-ins up (Library › Plug-ins) and switching them on in a chat. Only the page's own
//! commands ([`super::bridge`]) reach this. Adding a plug-in stores it switched off; enabling
//! it, and letting one of its tools run without asking, are raises: a native window shows
//! exactly what is confirmed, and what is stored must still be the same afterwards.
//!
//! A program or script path is only accepted from the file window opened here (or when it is
//! already stored), never as text from the page.

use super::config::{self, Kind, Pinned, Server, ToolSetting};
use super::{launch, offer};
use crate::chat::service::ChatService;
use crate::permissions::confirm::{McpFile, McpLaunch, RaiseAction};
use crate::settings::service::{body_object, only_keys};
use observatory_chats::is_valid_chat_id;
use observatory_ollama::CancelToken;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

const GONE: &str = "That plug-in is not there any more.";
const PICK: &str = "Choose the program and the script with the Choose buttons.";
const TOOL_CHANGED: &str =
    "This tool changed since the page showed it, so nothing was set. Look at it again.";
const NO_TOOL: &str = "The plug-in has no tool with that name any more.";

fn check_chat(chat: Option<&str>) -> Result<(), String> {
    match chat {
        Some(id) if !is_valid_chat_id(id) => Err("Invalid chat id".to_owned()),
        _ => Ok(()),
    }
}

fn load(svc: &ChatService, id: &str) -> Result<Server, String> {
    let settings = svc.plugins.settings().get().map_err(|e| e.to_string())?;
    config::find(&settings, svc.plugins.key(), id).ok_or_else(|| GONE.to_owned())
}

/// Changes one stored plug-in; an error when it is gone or `f` refuses.
fn change(
    svc: &ChatService,
    id: &str,
    f: impl FnOnce(&mut Server) -> Result<(), String>,
) -> Result<(), String> {
    let mut result = Err(GONE.to_owned());
    svc.plugins
        .settings()
        .update(|s| {
            config::change(s, svc.plugins.key(), id, |server| {
                let mut next = server.clone();
                result = f(&mut next);
                if result.is_ok() {
                    *server = next;
                }
            });
        })
        .map_err(|e| e.to_string())?;
    result
}

/// Everything the setup page and the message box's Plug-ins menu show.
pub fn state(svc: &ChatService, chat: Option<&str>) -> Result<Value, String> {
    check_chat(chat)?;
    let settings = svc.plugins.settings().get().map_err(|e| e.to_string())?;
    let engine = svc.permissions();
    let on = engine.plugins_for(chat);
    let (profile, _) = engine.profile_for(chat, &settings);
    let mode = engine.mode_for(chat, &settings);
    let servers: Vec<Value> = config::servers(&settings, svc.plugins.key())
        .iter()
        .map(|s| server_json(svc, s, on.contains(&s.id)))
        .collect();
    Ok(json!({
        "servers": servers,
        "maxServers": config::MAX_SERVERS,
        "presets": super::presets::json(),
        "kinds": config::KINDS
            .iter()
            .map(|k| json!({"id": k.id(), "label": k.label()}))
            .collect::<Vec<_>>(),
        "timeout": {
            "default": config::DEFAULT_TIMEOUT,
            "min": config::MIN_TIMEOUT,
            "max": config::MAX_TIMEOUT,
        },
        "maxOffered": offer::MAX_OFFERED,
        "chat": {
            "id": chat,
            "coding": profile.grants_capability(crate::permissions::model::Capability::Read),
            "plan": mode == crate::permissions::mode::Mode::Plan,
            "bypass": mode == crate::permissions::mode::Mode::Bypass,
        },
        "confirm": {
            "available": engine.confirm_note().is_none(),
            "note": engine.confirm_note(),
        },
    }))
}

fn server_json(svc: &ChatService, s: &Server, on_here: bool) -> Value {
    let confirmed = |path: &str| match &s.script {
        Some(f) if f.path == path => f.sha256.clone(),
        _ => s.program.sha256.clone(),
    };
    json!({
        "id": s.id,
        "name": s.name,
        "path": s.program.path,
        "sha256": s.program.sha256,
        "script": s.script.as_ref().map(|f| json!({"path": f.path, "sha256": f.sha256})),
        "args": s.args,
        "env": s.env,
        "enabled": s.enabled,
        "timeoutSecs": s.timeout_secs,
        "unverified": s.unverified(),
        "unsealed": s.unsealed,
        "changedFile": s.changed_file.as_ref().map(|now| json!({
            "path": now.path,
            "was": confirmed(&now.path),
            "now": now.sha256,
        })),
        "status": svc.plugins.status(&s.id),
        "folder": svc.plugins.folder(&s.id).display().to_string(),
        "onHere": on_here,
        "tools": s.tools.iter().map(|(name, t)| json!({
            "name": name,
            "setting": t.setting.id(),
            "kind": t.kind.id(),
            "description": t.description,
            "changed": t.changed,
            "saysChanges": t.says_changes,
            "saysNetwork": t.says_network,
            // Sent back when it is set: what you looked at.
            "fingerprint": t.fingerprint,
            // The usual rough measure: four characters to a token.
            "tokens": t.chars.div_ceil(4),
            "tooBig": t.chars > offer::MAX_DEFINITION,
        })).collect::<Vec<_>>(),
    })
}

/// Opens the system's file (or folder) window and returns what was chosen, checked.
/// `{"path": null}` when cancelled.
pub fn pick(svc: &ChatService, kind: &str) -> Result<Value, String> {
    let picker = svc
        .picker()
        .ok_or("No file window can be shown here, so nothing was chosen.")?;
    let (picked, program) = match kind {
        "program" => (
            picker.pick_program("Choose the plug-in’s program", cfg!(windows)),
            true,
        ),
        "script" => (
            picker.pick_program("Choose the script the program runs", false),
            false,
        ),
        "folder" => {
            let folder = picker.pick(
                crate::data::picker::Purpose::Restore,
                "Choose the folder to give the plug-in",
                None,
            );
            // A folder is only an argument: shown in full before anything runs.
            return Ok(json!({"path": folder.map(|f| f.display().to_string())}));
        }
        other => return Err(format!("Unknown choice: {other}")),
    };
    let Some(path) = picked.map(|p| p.display().to_string()) else {
        return Ok(json!({"path": null}));
    };
    launch::check_file(&path, if program { "program" } else { "script" }, program)?;
    svc.plugins.remember_pick(&path);
    Ok(json!({"path": path}))
}

/// The entry the page's form describes: switched off, with no hashes.
fn read_form(body: &Value) -> Result<Server, String> {
    let o = body_object(body)?;
    only_keys(
        o,
        &["id", "name", "path", "script", "args", "env", "timeoutSecs"],
    )?;
    let text = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or_default().trim();
    let pinned = |path: &str| Pinned {
        path: path.to_owned(),
        sha256: String::new(),
    };
    let args = match o.get("args") {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .and_then(|a| a.iter().map(|x| x.as_str().map(str::to_owned)).collect())
            .ok_or("The arguments must be a list of texts.")?,
    };
    let env: BTreeMap<String, String> = match o.get("env") {
        None => BTreeMap::new(),
        Some(v) => v
            .as_object()
            .and_then(|m| {
                m.iter()
                    .map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .collect()
            })
            .ok_or("The environment must be names with texts.")?,
    };
    let timeout_secs = match o.get("timeoutSecs") {
        None => config::DEFAULT_TIMEOUT,
        Some(v) => v
            .as_u64()
            .filter(|n| (config::MIN_TIMEOUT..=config::MAX_TIMEOUT).contains(n))
            .ok_or_else(|| {
                format!(
                    "The time limit is a whole number of seconds from {} to {}.",
                    config::MIN_TIMEOUT,
                    config::MAX_TIMEOUT
                )
            })?,
    };
    let server = Server {
        id: String::new(),
        name: text("name").to_owned(),
        program: pinned(text("path")),
        script: Some(text("script")).filter(|s| !s.is_empty()).map(pinned),
        args,
        env,
        enabled: false,
        timeout_secs,
        tools: BTreeMap::new(),
        changed_file: None,
        unsealed: false,
    };
    config::check(&server)?;
    Ok(server)
}

/// Adds a plug-in (switched off) or edits one. A change to what runs switches it off until it
/// is confirmed again; a new name or time limit does not.
pub fn save(svc: &ChatService, chat: Option<&str>, body: &Value) -> Result<Value, String> {
    check_chat(chat)?;
    let next = read_form(body)?;
    let files = |s: &Server| -> Vec<Pinned> {
        [Some(&s.program), s.script.as_ref()]
            .into_iter()
            .flatten()
            .cloned()
            .collect()
    };
    let paths_ok = |stored: &[Pinned]| {
        files(&next)
            .iter()
            .all(|f| svc.plugins.was_picked(&f.path) || stored.iter().any(|s| s.path == f.path))
    };
    let Some(id) = body.get("id").and_then(Value::as_str) else {
        if !paths_ok(&[]) {
            return Err(PICK.to_owned());
        }
        let mut full = false;
        svc.plugins
            .settings()
            .update(|s| {
                let mut all = config::servers(s, svc.plugins.key());
                full = all.len() >= config::MAX_SERVERS;
                if !full {
                    all.push(Server {
                        id: config::new_id(&next.name, &all),
                        ..next.clone()
                    });
                    config::store(s, svc.plugins.key(), &all);
                }
            })
            .map_err(|e| e.to_string())?;
        if full {
            return Err(format!(
                "Up to {} plug-ins. Remove one first.",
                config::MAX_SERVERS
            ));
        }
        return state(svc, chat);
    };
    let mut relaunch = false;
    change(svc, id, |s| {
        let old = files(s);
        if !paths_ok(&old) {
            return Err(PICK.to_owned());
        }
        s.name.clone_from(&next.name);
        s.timeout_secs = next.timeout_secs;
        if s.same_launch(&next) {
            return Ok(());
        }
        relaunch = true;
        // The hash stays for a file that is still used, so the confirmation can show the old
        // one beside the new one.
        let keep = |f: &Pinned| old.iter().find(|o| o.path == f.path).cloned();
        s.program = keep(&next.program).unwrap_or_else(|| next.program.clone());
        s.script = next
            .script
            .as_ref()
            .map(|f| keep(f).unwrap_or_else(|| f.clone()));
        s.args.clone_from(&next.args);
        s.env.clone_from(&next.env);
        s.enabled = false;
        s.changed_file = None;
        for tool in s.tools.values_mut() {
            if tool.setting == ToolSetting::Allow {
                tool.setting = ToolSetting::Ask;
            }
        }
        Ok(())
    })?;
    if relaunch {
        svc.plugins.stop(id);
    }
    state(svc, chat)
}

/// `enable`, `disable`, `stop`, `check` (start it now and list its tools), `resetTools`,
/// `remove`.
pub fn action(
    svc: &ChatService,
    chat: Option<&str>,
    id: &str,
    what: &str,
) -> Result<Value, String> {
    check_chat(chat)?;
    let server = load(svc, id)?;
    match what {
        "enable" => {
            enable(svc, &server)?;
            // Lists its tools. A failure is shown on its card.
            let _ = svc.plugins.ensure(id, &CancelToken::new());
        }
        "disable" => {
            change(svc, id, |s| {
                s.enabled = false;
                Ok(())
            })?;
            svc.plugins.stop(id);
        }
        "stop" => svc.plugins.stop(id),
        "check" => {
            if !server.enabled {
                return Err("Enable the plug-in first.".to_owned());
            }
            svc.plugins.ensure(id, &CancelToken::new())?;
        }
        "resetTools" => change(svc, id, |s| {
            for tool in s.tools.values_mut() {
                tool.setting = ToolSetting::Off;
                tool.kind = Kind::NotSure;
                tool.changed = false;
            }
            Ok(())
        })?,
        "remove" => {
            svc.plugins
                .settings()
                .update(|s| {
                    let mut all = config::servers(s, svc.plugins.key());
                    all.retain(|x| x.id != id);
                    config::store(s, svc.plugins.key(), &all);
                })
                .map_err(|e| e.to_string())?;
            svc.permissions().forget_plugin(id);
            svc.plugins.stop(id);
            svc.plugins.settle(id, Duration::from_secs(5));
            let note = svc.plugins.remove_folder(id).err();
            let mut now = state(svc, chat)?;
            now["notice"] = json!(note);
            return Ok(now);
        }
        other => return Err(format!("Unknown action: {other}")),
    }
    state(svc, chat)
}

/// The raise: the files are checked and held, the native window shows them, and only the entry
/// that was shown is enabled.
fn enable(svc: &ChatService, server: &Server) -> Result<(), String> {
    if server.enabled {
        return Ok(());
    }
    let files = launch::check_files(server)?;
    // Before you are asked, so a yes is never lost.
    svc.plugins.key().ready()?;
    // Without a valid seal the stored hash is no one's confirmation.
    let was = |old: &Pinned, now: &str| {
        (!server.unsealed && !old.sha256.is_empty() && !old.sha256.eq_ignore_ascii_case(now))
            .then(|| old.sha256.clone())
    };
    let count = |f: fn(ToolSetting) -> bool| {
        server
            .tools
            .values()
            .filter(|t| f(t.effective_setting()))
            .count()
    };
    let action = RaiseAction::McpEnable(Box::new(McpLaunch {
        id: server.id.clone(),
        name: server.name.clone(),
        program: McpFile {
            path: server.program.path.clone(),
            sha256: files.program.sha256.clone(),
            was: was(&server.program, &files.program.sha256),
            signer: Some(files.program.signer()),
        },
        script: server
            .script
            .as_ref()
            .zip(files.script.as_ref())
            .map(|(old, now)| McpFile {
                path: old.path.clone(),
                sha256: now.sha256.clone(),
                was: was(old, &now.sha256),
                signer: None,
            }),
        args: server.args.clone(),
        env: server.env.clone(),
        unverified: server.unverified(),
        unsealed: server.unsealed,
        tools_on: count(|s| s != ToolSetting::Off),
        tools_allowed: count(|s| s == ToolSetting::Allow),
    }));
    svc.permissions().raise(&action, || {
        change(svc, &server.id, |s| {
            if s != server {
                return Err(
                    "The plug-in was changed while you were confirming it, so nothing was enabled. Try again."
                        .to_owned(),
                );
            }
            s.program.sha256.clone_from(&files.program.sha256);
            if let (Some(script), Some(now)) = (&mut s.script, &files.script) {
                script.sha256.clone_from(&now.sha256);
            }
            s.enabled = true;
            s.changed_file = None;
            s.unsealed = false;
            Ok(())
        })
    })
}

/// Everything the model is sent about a tool, exactly as a request carries it, read from the
/// running plug-in (which is started if needed). The texts are raw: the page makes characters
/// that can't be seen visible.
pub fn definition(svc: &ChatService, id: &str, name: &str) -> Result<Value, String> {
    if !load(svc, id)?.enabled {
        return Err("Enable the plug-in first.".to_owned());
    }
    let live = svc.plugins.ensure(id, &CancelToken::new())?;
    let tools = live.tools();
    let tool = tools.iter().find(|t| t.name == name).ok_or(NO_TOOL)?;
    if tool.definition.is_null() {
        return Err(offer::CANNOT_SEND.to_owned());
    }
    let function = &tool.definition["function"];
    Ok(json!({
        "fingerprint": tool.fingerprint,
        "name": function["name"],
        "description": function["description"],
        // How long the description is when only its start is sent.
        "cutFrom": tool.cut,
        "parameters": serde_json::to_string_pretty(&function["parameters"])
            .map_err(|e| e.to_string())?,
    }))
}

/// Sets what a tool does (`kind`) and whether it is offered (`setting`). `seen` is the
/// fingerprint of the definition the page showed; everything but switching off needs it to be
/// the stored one. Running a tool without asking is a raise, for exactly one kind; "Not sure"
/// can never run without asking.
pub fn set_tool(
    svc: &ChatService,
    chat: Option<&str>,
    id: &str,
    name: &str,
    setting: Option<&str>,
    kind: Option<&str>,
    seen: Option<&str>,
) -> Result<Value, String> {
    check_chat(chat)?;
    let kind = kind
        .map(|k| Kind::parse(k).ok_or_else(|| format!("Unknown kind: {k}")))
        .transpose()?;
    let setting = setting
        .map(|s| ToolSetting::parse(s).ok_or_else(|| format!("Unknown setting: {s}")))
        .transpose()?;
    let server = load(svc, id)?;
    let shown = server.tools.get(name).ok_or(NO_TOOL)?.clone();
    let only_off = kind.is_none() && setting == Some(ToolSetting::Off);
    if !only_off && seen != Some(shown.fingerprint.as_str()) {
        return Err(TOOL_CHANGED.to_owned());
    }
    let mut wanted = shown.clone();
    if let Some(kind) = kind
        && kind != wanted.kind
    {
        wanted.kind = kind;
        // You allowed it as something else.
        if wanted.setting == ToolSetting::Allow {
            wanted.setting = ToolSetting::Ask;
        }
    }
    if let Some(setting) = setting {
        if setting != ToolSetting::Off && wanted.chars > offer::MAX_DEFINITION {
            return Err(offer::CANNOT_SEND.to_owned());
        }
        if setting == ToolSetting::Allow && wanted.kind == Kind::NotSure {
            return Err(
                "Say what this tool does first. A tool marked “Not sure” always asks.".to_owned(),
            );
        }
        wanted.setting = setting;
    }
    wanted.changed = false;
    let apply = || {
        change(svc, id, |s| {
            let tool = s.tools.get_mut(name).ok_or(NO_TOOL)?;
            if *tool != shown {
                return Err(TOOL_CHANGED.to_owned());
            }
            *tool = wanted.clone();
            Ok(())
        })
    };
    // You allow it as one kind: another kind is another confirmation.
    if wanted.setting == ToolSetting::Allow
        && (shown.setting != ToolSetting::Allow || shown.kind != wanted.kind)
    {
        let action = RaiseAction::McpToolAllow {
            server: server.id.clone(),
            name: server.name.clone(),
            tool: name.to_owned(),
            kind: wanted.effective_kind(),
            description: wanted.description.clone(),
            fingerprint: wanted.fingerprint.clone(),
        };
        svc.permissions().raise(&action, apply)?;
    } else {
        apply()?;
    }
    state(svc, chat)
}

/// Switches a plug-in on or off in one chat (`None` = the next new chat), for this session.
pub fn set_chat(
    svc: &ChatService,
    chat: Option<&str>,
    id: &str,
    on: bool,
) -> Result<Value, String> {
    check_chat(chat)?;
    if on && !load(svc, id)?.enabled {
        return Err("Enable the plug-in in Library › Plug-ins first.".to_owned());
    }
    svc.permissions().set_plugin(chat, id, on);
    state(svc, chat)
}
