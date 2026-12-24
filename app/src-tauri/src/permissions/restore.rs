//! Permissions and S3's restore (review S2b, item 2). A restore brings `settings.json` back
//! whole, and with it the permission settings: `mode` (the default profile), `allowedFolders`
//! (the workspace), `askBeforeLookup` and `permissionRules`, and since S8b
//! `localAi.allowUnsigned` ("Allow an unsigned Ollama", itself a raise). Taking broader ones
//! from a backup is a raise, so:
//!
//! - the restore check lists every permission difference ([`diff`], in plain words, raises and
//!   lowerings apart);
//! - staging asks for the native confirmation when there is any raise; without a yes the
//!   pending restore records `keepPermissions`, and at the next start, right after the restore
//!   is committed, the permission settings in use just before it are written back
//!   ([`keep`] / [`put_back`]). Everything else comes from the backup.
//! - Lowering needs no dialog: a backup that only narrows permissions is restored as it is.

use super::model::{EDIT_APPROVAL_KEY, EditApproval};
use super::rules::{RULES_KEY, SavedRule, saved_rules};
use observatory_chats::{JsonValue, Settings, local_v1};
use serde_json::{Value, json};
use std::path::Path;

use crate::remote_ollama::{Config, Kind};
/// The settings keys that carry permissions.
pub const KEYS: [&str; 12] = [
    "mode",
    "allowedFolders",
    "askBeforeLookup",
    RULES_KEY,
    EDIT_APPROVAL_KEY,
    crate::dev::commands::RULES,
    super::mode::MODE_KEY,
    super::mode::CHAT_MODES_KEY,
    super::mode::TRUST_KEY,
    super::mode::GRANTS_KEY,
    crate::remote_ollama::KEY,
    crate::remote_ollama::SERVER_KEY,
];

/// S8b: "Allow an unsigned Ollama" lives inside `localAi` (with switches that are not
/// permissions), so it is kept on its own: this is its name in [`keep`]'s value.
pub const KEEP_ALLOW_UNSIGNED: &str = "localAi.allowUnsigned";
const ALLOW_UNSIGNED: &str = "allowUnsigned";

/// The permission differences between the settings in use and a backup's.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Diff {
    /// Changes that would give the model more access (need the native confirmation).
    pub raises: Vec<String>,
    /// Changes that would give it less (no confirmation).
    pub lowers: Vec<String>,
}

impl Diff {
    pub fn to_json(&self) -> Value {
        json!({ "raises": self.raises, "lowers": self.lowers })
    }
}

/// A settings file read the way the settings store reads it (missing or damaged = defaults).
pub fn read_settings(file: &Path) -> Settings {
    match std::fs::read(file) {
        Ok(bytes) => match local_v1::decode_json(&bytes) {
            Ok(v) => Settings::clean(&v),
            Err(_) => Settings::default(),
        },
        Err(_) => Settings::default(),
    }
}

fn profile_name(mode: &str) -> &'static str {
    if mode == "developer" {
        "Coding"
    } else {
        "Chat Only"
    }
}

/// Every permission difference from `now` (the settings in use) to `then` (the backup's).
pub fn diff(now: &Settings, then: &Settings) -> Diff {
    let mut d = Diff::default();
    for kind in Kind::ALL {
        let before = Config::public(kind, now);
        let after = Config::public(kind, then);
        if before["address"] == after["address"] {
            continue;
        }
        match (kind, after["address"].as_str()) {
            (Kind::Ollama, Some(address)) => d.raises.push(format!("Send chats to Ollama at {address}. This address could be outside your home network. Ollama has no login, and HTTP is unencrypted.")),
            (Kind::Compatible, Some(address)) => d.raises.push(format!("Send chats to your own server at {address}. Observatory sends it no login or key, and HTTP is unencrypted.")),
            (Kind::Ollama, None) => d
                .lowers
                .push("Turn off Ollama on another computer".to_owned()),
            (Kind::Compatible, None) => d.lowers.push("Turn off your own server".to_owned()),
        }
    }
    // The default profile.
    let (a, b) = (now.mode() == "developer", then.mode() == "developer");
    if a != b {
        let text = format!(
            "Profile for new chats: {} → {}",
            profile_name(now.mode()),
            profile_name(then.mode())
        );
        if b { &mut d.raises } else { &mut d.lowers }.push(text);
    }
    // Workspace folders (compared without case on Windows; S9: with their case on Linux, where
    // `/a/Proj` and `/a/proj` are two folders, so a backup's other folder is a raise).
    let same = |x: &str, f: &str| {
        if cfg!(windows) {
            x.eq_ignore_ascii_case(f)
        } else {
            x == f
        }
    };
    let has = |list: &[&str], f: &str| list.iter().any(|x| same(x, f));
    let (fa, fb) = (now.allowed_folders(), then.allowed_folders());
    for f in &fb {
        if !has(&fa, f) {
            d.raises.push(format!("Workspace folder added: {f}"));
        }
    }
    for f in &fa {
        if !has(&fb, f) {
            d.lowers.push(format!("Workspace folder removed: {f}"));
        }
    }
    // Asking before each lookup.
    match (now.ask_before_lookup(), then.ask_before_lookup()) {
        (true, false) => d.raises.push("Ask before each lookup: on → off".to_owned()),
        (false, true) => d.lowers.push("Ask before each lookup: off → on".to_owned()),
        _ => {}
    }
    use super::mode::{self, Mode};
    let (from, to) = (Mode::default_for(now), Mode::default_for(then));
    if from != to {
        let text = format!("Default permission mode: {} → {}", from.label(), to.label());
        if to == Mode::Plan || from != Mode::Plan && to == Mode::Manual {
            d.lowers.push(text);
        } else {
            d.raises.push(text);
        }
    }
    let modes = |settings: &Settings| {
        settings
            .get(mode::CHAT_MODES_KEY)
            .and_then(JsonValue::as_object)
            .filter(|m| !m.is_empty())
            .cloned()
    };
    if modes(now) != modes(then) {
        d.raises.push("Restore per-chat permission choices.".into());
    }
    let trusted = mode::trusted_projects(now);
    let restored = mode::trusted_projects(then);
    for project in restored.iter().filter(|p| !trusted.contains(p)) {
        d.raises
            .push(format!("Trust tests, builds and code checks in {project}"));
    }
    for project in trusted.iter().filter(|p| !restored.contains(p)) {
        d.lowers
            .push(format!("Revoke test and build trust in {project}"));
    }
    // H2: how file changes are approved.
    let (ea, eb) = (
        EditApproval::from_settings(now),
        EditApproval::from_settings(then),
    );
    if ea != eb {
        let text = format!("Edit approval: {} → {}", ea.label(), eb.label());
        if ea.is_raise_to(eb) {
            &mut d.raises
        } else {
            &mut d.lowers
        }
        .push(text);
    }
    // S8b: "Allow an unsigned Ollama" (starting an ollama.exe with no signature).
    match (
        now.local_ai_flag(ALLOW_UNSIGNED),
        then.local_ai_flag(ALLOW_UNSIGNED),
    ) {
        (false, true) => d
            .raises
            .push("Allow an unsigned Ollama: off → on".to_owned()),
        (true, false) => d
            .lowers
            .push("Allow an unsigned Ollama: on → off".to_owned()),
        _ => {}
    }
    let current_commands = crate::dev::commands::rules(now);
    let restored_commands = crate::dev::commands::rules(then);
    for (from, to, descriptions, verb) in [
        (
            &current_commands,
            &restored_commands,
            &mut d.raises,
            "added",
        ),
        (
            &restored_commands,
            &current_commands,
            &mut d.lowers,
            "removed",
        ),
    ] {
        descriptions.extend(to.iter().filter(|r| !from.contains(r)).map(|r| {
            format!(
                "Command approval {verb}: {} {} in {}",
                r.executable,
                json!(r.arg_prefix),
                r.project
            )
        }));
    }
    // Saved rules: an added "always allow" is a raise; an added ask or deny, or a removed
    // allow, narrows; a removed ask or deny widens.
    let (ra, rb) = (saved_rules(now), saved_rules(then));
    let in_list = |list: &[SavedRule], r: &SavedRule| list.iter().any(|x| x.same_target(r));
    for r in &rb {
        if !in_list(&ra, r) {
            let text = format!("Saved permission added: {}", r.description());
            if r.removal_raises_access() {
                &mut d.lowers
            } else {
                &mut d.raises
            }
            .push(text);
        }
    }
    for r in &ra {
        if !in_list(&rb, r) {
            let text = format!("Saved permission removed: {}", r.description());
            if r.removal_raises_access() {
                &mut d.raises
            } else {
                &mut d.lowers
            }
            .push(text);
        }
    }
    d
}

/// The permission settings to keep: each key's value in `now` (missing ones as their
/// defaults, so nothing broader survives).
pub fn keep(now: &Settings) -> Value {
    let folders: Vec<&str> = now.allowed_folders();
    let rules = now
        .get(RULES_KEY)
        .map_or(json!([]), JsonValue::to_serde_json);
    json!({
        "mode": if now.mode() == "developer" { "developer" } else { "chat" },
        "allowedFolders": folders,
        "askBeforeLookup": now.ask_before_lookup(),
        RULES_KEY: rules,
        EDIT_APPROVAL_KEY: EditApproval::from_settings(now).id(),
        (crate::dev::commands::RULES): crate::dev::commands::rules(now),
        (super::mode::MODE_KEY): super::mode::Mode::default_for(now).id(),
        (super::mode::CHAT_MODES_KEY): now.get(super::mode::CHAT_MODES_KEY).and_then(JsonValue::as_object),
        (super::mode::TRUST_KEY): super::mode::trusted_projects(now),
        (super::mode::GRANTS_KEY): now.get(super::mode::GRANTS_KEY).map(JsonValue::to_serde_json),
        KEEP_ALLOW_UNSIGNED: now.local_ai_flag(ALLOW_UNSIGNED),
        (crate::remote_ollama::KEY): now.get(crate::remote_ollama::KEY).map(JsonValue::to_serde_json),
        (crate::remote_ollama::SERVER_KEY): now.get(crate::remote_ollama::SERVER_KEY).map(JsonValue::to_serde_json),
    })
}

/// Writes the kept permission settings into `settings` (the restored ones).
pub fn put_back(settings: &mut Settings, kept: &Value) {
    for key in KEYS {
        if let Some(v) = kept.get(key) {
            settings.set(key, JsonValue::from(v.clone()));
        } else if matches!(
            key,
            super::mode::MODE_KEY
                | super::mode::CHAT_MODES_KEY
                | super::mode::TRUST_KEY
                | super::mode::GRANTS_KEY
                | crate::remote_ollama::KEY
                | crate::remote_ollama::SERVER_KEY
        ) {
            settings.set(key, JsonValue::Null);
        }
    }
    // Only this switch: the backup's other Local AI switches stay restored.
    if let Some(allow) = kept.get(KEEP_ALLOW_UNSIGNED).and_then(Value::as_bool) {
        let mut ai = settings.local_ai();
        ai.insert(ALLOW_UNSIGNED, allow);
        settings.set(observatory_chats::LOCAL_AI, ai);
    }
}
