//! Settings and model management behind the Settings page, independent of Tauri so it can be
//! tested against a fake Ollama. [`crate::settings::bridge`] wraps each method in a command.
//!
//! Ported from LOCAL's `server/routes/settings.js`, `server/routes/models.js` and
//! `server/validate.js`: the same accepted fields, the same checks in the same order and the
//! same plain-English errors. Storage is `observatory_chats::SettingsStore` (LOCAL's
//! `settings.json` format). `resolve_setup` turns stored options into request options
//! for chat and Settings.
//!
//! The webview contract is `docs/architecture/2026-12-09-phase2c-chat-contract.md` (2d-1).

use crate::dev::model_profiles::{self, Calling, ToolProfile};
use crate::paths::{
    LOCAL_FOLDER_EXAMPLE, LOCAL_FOLDER_KEY, MODELS_FOLDER_EXAMPLE, MODELS_FOLDER_KEY,
};
use crate::remote_ollama::{self, Destination, check_model_id};
use crate::settings::appearance;
use observatory_chats::{
    APPEARANCE, ASK_BEFORE_LOOKUP, BACKUP_REMINDER, BACKUP_REMINDERS, INTERFACE, INTERFACE_CHOICES,
    INTERFACE_SWITCHES, JsonObject, JsonValue, LOCAL_AI, LOCAL_AI_DEFAULTS, SETUP, SETUP_CHOICES,
    SETUP_SKIP, Settings, SettingsStore, UPDATE_MODES, UPDATES,
};
use observatory_ollama::{ModelDetails, OPTION_LIMITS, OllamaClient, filter_options};

/// H1: one model's tool-profile overrides, under `perModel[<model>]`.
pub const TOOLS_KEY: &str = "tools";
use serde_json::{Map, Number, Value, json};
use std::sync::Arc;

/// LOCAL's `MAX_SYSTEM_PROMPT_CHARS`.
pub const MAX_SYSTEM_PROMPT_CHARS: usize = 20_000;

/// A JavaScript number as JSON: whole numbers without a fraction (`64`, not `64.0`).
fn js_number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9.0e15 {
        Value::Number(Number::from(n as i64))
    } else {
        Number::from_f64(n).map_or(Value::Null, Value::Number)
    }
}

/// The chat picker's check (ui/js/chat/modelpick.js `embeddingOnly`): a model that can only
/// make embeddings, by Ollama's capabilities. Unknown: it can chat.
pub(crate) fn embedding_only(capabilities: &[String]) -> bool {
    let has = |what: &str| capabilities.iter().any(|c| c == what);
    has("embedding") && !has("completion")
}

/// The model a reply uses when none is named (the side chat): the saved one, else the first
/// installed one. A model that can only embed is passed over, saved or not, as the chat picker
/// does. `details` is only asked about this computer's models; one it cannot read can chat.
pub(crate) fn model_for_settings(
    settings: &Settings,
    installed: impl FnOnce() -> observatory_ollama::Result<Vec<observatory_ollama::ModelSummary>>,
    details: impl Fn(&str) -> observatory_ollama::Result<ModelDetails>,
) -> Result<String, String> {
    let can_chat = |name: &str| {
        remote_ollama::is_connected(name)
            || !details(name).is_ok_and(|d| embedding_only(&d.capabilities))
    };
    let saved = settings.model();
    if !saved.is_empty() && can_chat(saved) {
        return Ok(saved.to_owned());
    }
    let installed = installed().map_err(|e| e.message)?;
    let none = if installed.is_empty() {
        "Install a model first"
    } else {
        "Install a chat model first: the installed models can only make embeddings."
    };
    installed
        .into_iter()
        .map(|model| model.name)
        .find(|name| can_chat(name))
        .ok_or_else(|| none.to_owned())
}

/// What one reply runs with: LOCAL's `resolveModel` result.
#[derive(Clone, Debug)]
pub struct Setup {
    pub agent: crate::dev::effort::Bundle,
    pub permission_mode: crate::permissions::mode::Mode,
    pub details: ModelDetails,
    pub destination: Option<Destination>,
    /// The owner's own instructions, trimmed (LOCAL's `composeSystemPrompt` in chat mode).
    pub system_prompt: String,
    /// `prefs.think === true`: off unless turned on for this model.
    pub think: bool,
    /// The saved option overrides, filtered fail-closed.
    pub options: Map<String, Value>,
    /// LOCAL's `contextLimitOf`: the `num_ctx` sent, else the model's own setting.
    pub context_limit: Option<u64>,
    /// Developer mode is on, there are allowed folders and the model can use tools (LOCAL:
    /// otherwise it is a normal chat).
    pub developer: bool,
    /// The allowed folders (Developer mode).
    pub folders: Vec<String>,
    /// H2: the write tools are offered (Developer mode, and the chat's profile grants Write).
    /// Set from the chat's profile by the chat service; false here.
    pub edits: bool,
    pub reads: bool,
    pub commands: bool,
    /// F3: for a reply on another computer, each folder and capability it was granted when it
    /// started. Every pair must still be granted before each request is sent.
    pub remote_grants: Vec<(crate::permissions::model::Capability, String)>,
    /// S18a: a quick ask. No file tools, commands, skills, plug-ins or knowledge,
    /// whatever the settings say ([`Setup::into_chat_only`]).
    pub chat_only: bool,
    /// H7: whose notes this reply may use (empty: memory is off for it). Set from the chat's
    /// profile by the chat service.
    pub memory: Vec<crate::memory::Scope>,
    /// H7: the project whose memory the model may propose notes for.
    pub remember: Option<crate::memory::Scope>,
    /// H7: memory is on, but this model runs on another computer, which never gets notes.
    pub memory_withheld: bool,
    /// D20: the plug-ins (ids) this reply uses. Set from the chat by the chat service.
    pub plugins: Vec<String>,
    /// D20: the plug-in tools offered, chosen when the reply starts and never changed after.
    pub mcp: Vec<crate::mcp::offer::Offered>,
    /// Lookups per reply (Developer mode): H1, the model's tool profile's budget, never above
    /// Settings › Developer's "Lookups per reply".
    pub max_lookups: u64,
    /// H1: how Developer mode works with this model (calling, thinking, prompt lines, budget).
    pub tools: ToolProfile,
    /// The settings the reply was set up from (skills read their switches here).
    pub settings: Settings,
}

impl Setup {
    /// S18a: takes away everything but talking: folders, lookups, changes, commands, plug-ins
    /// and skills.
    pub fn into_chat_only(mut self) -> Self {
        self.chat_only = true;
        self.developer = false;
        self.reads = false;
        self.edits = false;
        self.commands = false;
        self.folders.clear();
        self.remote_grants.clear();
        self.plugins.clear();
        self.mcp.clear();
        self.memory.clear();
        self.remember = None;
        self.memory_withheld = false;
        self.permission_mode = crate::permissions::mode::Mode::Manual;
        self
    }

    pub fn wire_model(&self) -> &str {
        remote_ollama::model_name(&self.details.name)
    }

    pub fn destination(&self) -> &Destination {
        self.destination
            .as_ref()
            .expect("a routed setup has a destination")
    }

    /// The offered plug-in tool the model calls `name`.
    pub fn plugin_tool(&self, name: &str) -> Option<&crate::mcp::offer::Offered> {
        self.mcp.iter().find(|t| t.wire == name)
    }

    /// Whether this model can use the file tools: Ollama says it can call tools and its tool
    /// profile doesn't turn them off.
    pub fn can_call_tools(&self) -> bool {
        self.details.tools && self.tools.calling == Calling::Native
    }

    /// H1: the thinking switch for request number `round` of a reply. Chat mode, and any model
    /// whose own Thinking switch is on, keep that switch; in Developer mode the tool profile
    /// decides the rest (off, on, or the first request only).
    pub fn think_at(&self, round: usize) -> bool {
        if !self.developer {
            return self.think;
        }
        self.agent.thinks(round, false, false)
    }
}

/// The owner's saved options for a model, as sent. Only valid overrides reach Ollama; the
/// model's own parameters apply to everything else.
pub fn model_options(settings: &Settings, name: &str) -> Map<String, Value> {
    let overrides = settings
        .model_prefs(name)
        .options
        .iter()
        // A compatible server's context is set when it starts, so none is claimed or sent.
        .filter(|(key, _)| *key != "num_ctx" || !remote_ollama::is_server(name))
        .map(|(key, value)| (key.to_owned(), value.to_serde_json()))
        .collect();
    filter_options(&overrides)
}

/// LOCAL's `resolveModel` for a model whose details are already known.
pub fn resolve_setup(settings: &Settings, details: ModelDetails) -> Setup {
    let prefs = settings.model_prefs(&details.name);
    let options = model_options(settings, &details.name);
    let context_limit = options
        .get("num_ctx")
        .and_then(Value::as_f64)
        .map(|n| n as u64)
        .or(details.configured_context);
    // Security review 2026-12-09: the stored list is checked again at every turn, so a
    // hand-edited or imported `settings.json` can't allow a drive, a share or a system folder.
    let folders = crate::dev::policy::usable_folders(&stored_folders(settings));
    let tools = model_profiles::resolve(
        &details,
        settings
            .per_model()
            .get(&details.name)
            .and_then(JsonValue::as_object)
            .and_then(|p| p.get(TOOLS_KEY)),
        settings.max_lookups(),
    );
    let agent = crate::dev::effort::Effort::for_chat(settings, None).bundle(
        settings,
        &details.name,
        &tools,
    );
    Setup {
        agent,
        permission_mode: crate::permissions::mode::Mode::default_for(settings),
        developer: settings.mode() == "developer"
            && !folders.is_empty()
            && details.tools
            && tools.calling == Calling::Native,
        folders,
        edits: false,
        reads: true,
        commands: crate::permissions::mode::Mode::default_for(settings)
            == crate::permissions::mode::Mode::Plan,
        remote_grants: Vec::new(),
        chat_only: false,
        memory: Vec::new(),
        remember: None,
        memory_withheld: false,
        plugins: Vec::new(),
        mcp: Vec::new(),
        max_lookups: tools.budget,
        tools,
        settings: settings.clone(),
        system_prompt: settings.system_prompt().trim().to_owned(),
        think: prefs.think,
        options,
        context_limit,
        details,
        destination: None,
    }
}

// ---- LOCAL's validate.js -------------------------------------------------------------------

pub(crate) fn body_object(body: &Value) -> Result<&Map<String, Value>, String> {
    body.as_object()
        .ok_or_else(|| "Body must be a JSON object".to_owned())
}

pub(crate) fn only_keys(body: &Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    match body.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(key) => Err(format!("Unknown field: {key}")),
        None => Ok(()),
    }
}

fn one_of(value: &Value, options: &[&str], name: &str) -> Result<(), String> {
    if value.as_str().is_some_and(|v| options.contains(&v)) {
        Ok(())
    } else {
        Err(format!("{name} must be one of: {}", options.join(", ")))
    }
}

pub(crate) fn boolean(value: &Value, name: &str) -> Result<bool, String> {
    value
        .as_bool()
        .ok_or_else(|| format!("{name} must be true or false"))
}

pub(crate) fn text(value: &Value, name: &str, max: usize, allow_empty: bool) -> Result<(), String> {
    let Some(s) = value.as_str() else {
        return Err(format!("{name} must be text"));
    };
    if s.encode_utf16().count() > max {
        return Err(format!("{name} is too long (max {max} characters)"));
    }
    if !allow_empty && s.trim().is_empty() {
        return Err(format!("{name} is empty"));
    }
    Ok(())
}

fn number(value: &Value, name: &str, min: f64, max: f64, integer: bool) -> Result<f64, String> {
    let Some(n) = value.as_f64().filter(|n| n.is_finite()) else {
        return Err(format!("{name} must be a number"));
    };
    if integer && n.fract() != 0.0 {
        return Err(format!("{name} must be a whole number"));
    }
    if n < min || n > max {
        return Err(format!("{name} must be between {min} and {max}"));
    }
    Ok(n)
}

fn model_name(value: Option<&Value>) -> Result<String, String> {
    let name = value
        .and_then(Value::as_str)
        .ok_or_else(|| "Invalid model name".to_owned())?;
    check_model_id(name)?;
    Ok(name.to_owned())
}

pub(crate) fn store_error(e: observatory_chats::ChatError) -> String {
    e.to_string()
}

/// `fileState` for the page: `readOnly` (why the file is never saved over, or null),
/// `problem` (what is wrong, or null), `setAside` (earlier copies kept, by name) and `folder`
/// (the data folder that holds them, for Show folder).
pub fn file_state_json(
    state: &observatory_chats::SettingsFileState,
    file: &std::path::Path,
) -> Value {
    json!({
        "readOnly": state.read_only,
        "problem": state.problem,
        "setAside": state.set_aside,
        "folder": file.parent().map(|p| p.display().to_string()),
    })
}

/// The labels the Interface and Appearance tabs use, for error messages and profile changes.
pub(crate) fn interface_label(key: &str) -> &'static str {
    match key {
        "textSize" => "Text size",
        "density" => "Density",
        "sendKey" => "Send key",
        "sideChat" => "Side chat when Chat opens",
        "chatWidth" => "Chat width",
        "monitorStrip" => "Monitor strip on Chat",
        "showLabs" => "Show Labs",
        "labArena" => "Show Arena in Labs",
        "labBench" => "Show Bench in Labs",
        "labWorkflows" => "Show Workflows in Labs",
        "renderMaths" => "Render maths",
        "colourCode" => "Colour code",
        // S12b
        "fontFamily" => "Font",
        "lineSpacing" => "Line spacing",
        "sidebarSide" => "Sidebar side",
        "sidebarStart" => "Sidebar when Observatory starts",
        "statusChip" => "Status chip place",
        "stripPlace" => "Monitor strip place",
        "motion" => "Motion",
        "chipAttach" => "Attach chip",
        "chipThinking" => "Thinking chip",
        "chipContext" => "Context meter chip",
        "chipModel" => "Model chip",
        "chipSideChat" => "Side chat chip",
        "chipKnowledge" => "Knowledge chip",
        _ => "Show the key hint",
    }
}

/// Checks a partial `interface` change (Observatory's own key): an object of known keys, each
/// one of its allowed values. Returns the changes in order.
pub(crate) fn interface_changes(value: &Value) -> Result<Vec<(String, JsonValue)>, String> {
    let Some(o) = value.as_object() else {
        return Err("interface must be an object".to_owned());
    };
    let mut out = Vec::new();
    for (key, v) in o {
        if INTERFACE_SWITCHES.iter().any(|(k, _)| k == key) {
            boolean(v, interface_label(key))?;
        } else if let Some((_, allowed, _)) = INTERFACE_CHOICES.iter().find(|(k, ..)| k == key) {
            one_of(v, allowed, interface_label(key))?;
        } else {
            return Err(format!("Unknown interface setting: {key}"));
        }
        out.push((key.clone(), v.clone().into()));
    }
    Ok(out)
}

/// S8a: a partial `localAi` change: an object of known switches, each true or false.
fn local_ai_changes(value: &Value) -> Result<Vec<(String, bool)>, String> {
    let Some(o) = value.as_object() else {
        return Err("localAi must be an object".to_owned());
    };
    let mut out = Vec::new();
    for (key, v) in o {
        if !LOCAL_AI_DEFAULTS.iter().any(|(k, _)| k == key) {
            return Err(format!("Unknown Local AI setting: {key}"));
        }
        let on = boolean(v, "A Local AI setting")?;
        // S9: a switch this system fixes is refused with the reason (none on Windows).
        if let Some(why) = crate::local_ai::fixed_refusal(key, on) {
            return Err(why);
        }
        out.push((key.clone(), on));
    }
    Ok(out)
}

/// S8b: a partial `updates` change: `mode` (one of [`UPDATE_MODES`]) and/or `disclosed`
/// (true or false).
fn updates_changes(value: &Value) -> Result<Vec<(String, JsonValue)>, String> {
    let Some(o) = value.as_object() else {
        return Err("updates must be an object".to_owned());
    };
    let mut out = Vec::new();
    for (key, v) in o {
        match key.as_str() {
            "mode" => one_of(v, &UPDATE_MODES, "Updates")?,
            "disclosed" => {
                boolean(v, "disclosed")?;
            }
            _ => return Err(format!("Unknown updates setting: {key}")),
        }
        out.push((key.clone(), v.clone().into()));
    }
    Ok(out)
}

/// S8a: the setup's progress: `"skip"`, or a `{ state, step, path, noticeDismissed }` object
/// whose values are each one of the allowed ones. Returns it as stored.
fn setup_value(value: &Value) -> Result<JsonValue, String> {
    if value.as_str() == Some(SETUP_SKIP) {
        return Ok(JsonValue::from(SETUP_SKIP));
    }
    let Some(o) = value.as_object() else {
        return Err("setup must be \"skip\" or an object".to_owned());
    };
    let mut out = JsonObject::new();
    for (key, v) in o {
        if key == "noticeDismissed" {
            out.insert("noticeDismissed", boolean(v, "noticeDismissed")?);
        } else if let Some((_, allowed, _)) = SETUP_CHOICES.iter().find(|(k, ..)| k == key) {
            one_of(v, allowed, key)?;
            out.insert(key, JsonValue::from(v.clone()));
        } else {
            return Err(format!("Unknown setup field: {key}"));
        }
    }
    Ok(JsonValue::Object(out))
}

pub(crate) fn energy_cost(settings: &Settings) -> Option<f64> {
    settings
        .get("energyCostPerKwh")
        .and_then(JsonValue::as_f64)
        .filter(|value| (0.0..=10000.0).contains(value))
}

/// S12b: the stored `appearance` object as JSON (unchecked).
fn appearance_raw(settings: &Settings) -> Value {
    Value::Object(
        settings
            .appearance_raw()
            .iter()
            .map(|(k, x)| (k.to_owned(), x.to_serde_json()))
            .collect(),
    )
}

/// The folder settings Observatory keeps for itself (S1b, moved out of the page's
/// `localStorage`): `(key, label, example)`. Empty text means no override.
const FOLDER_SETTINGS: [(&str, &str, &str); 2] = [
    (MODELS_FOLDER_KEY, "Models folder", MODELS_FOLDER_EXAMPLE),
    (
        LOCAL_FOLDER_KEY,
        "The old import folder",
        LOCAL_FOLDER_EXAMPLE,
    ),
];

/// A stored folder setting as text: empty when unset, not text, or no longer a valid full
/// path (a hand-edited file), so the page and the services can handle the unset value.
pub(crate) fn folder_setting(settings: &Settings, key: &str) -> String {
    let example = FOLDER_SETTINGS
        .iter()
        .find(|(k, ..)| *k == key)
        .map_or("", |(_, _, e)| e);
    settings
        .get(key)
        .and_then(JsonValue::as_str)
        .filter(|t| !t.is_empty() && crate::data::usage::check_folder(t, example).is_ok())
        .map(|t| t.trim().to_owned())
        .unwrap_or_default()
}

/// Checks a folder setting from the page: text, empty or a full folder path.
fn folder_change(value: &Value, label: &str, example: &str) -> Result<JsonValue, String> {
    let Some(text) = value.as_str() else {
        return Err(format!("{label} must be text"));
    };
    if text.trim().is_empty() {
        return Ok(JsonValue::from(""));
    }
    let path = crate::data::usage::check_folder(text, example)?;
    Ok(JsonValue::from(path.display().to_string()))
}

/// The stored `allowedFolders`, as text.
pub(crate) fn stored_folders(settings: &Settings) -> Vec<String> {
    settings
        .allowed_folders()
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// The settings the app sees (`app_value`) plus, when there are any, `refusedFolders`: stored folders the
/// rules refuse (`[{path, reason}]`), which are ignored. Settings › Developer shows them (security review
/// 2026-12-09).
pub(crate) fn public_with_refused(settings: &Settings) -> Value {
    use crate::permissions::model::{EDIT_APPROVAL_KEY, EditApproval};

    let mut v = settings.app_value().to_serde_json();
    if let Some(o) = v.as_object_mut() {
        o.insert(
            EDIT_APPROVAL_KEY.to_owned(),
            Value::from(EditApproval::from_settings(settings).id()),
        );
        for kind in remote_ollama::Kind::ALL {
            o.insert(
                kind.key().into(),
                remote_ollama::Config::public(kind, settings),
            );
        }
        o.insert("energyCostPerKwh".into(), json!(energy_cost(settings)));
        for key in [crate::game_mode::ENABLED, crate::game_mode::UNLOAD] {
            o.insert(key.into(), json!(crate::game_mode::enabled(settings, key)));
        }
        use crate::dev::commands;
        o.insert(commands::LIMITS.into(), commands::settings_limits(settings));
        o.insert(
            crate::knowledge::limits::KEY.into(),
            crate::knowledge::limits::public(settings),
        );
        o.insert(
            crate::memory::settings::KEY.into(),
            crate::memory::settings::public(settings),
        );
        o.insert(commands::RULES.into(), json!(commands::rules(settings)));
        for key in [
            crate::chat::context::AUTO_COMPACT_KEY,
            crate::dev::context::EMBEDDING_CPU_KEY,
        ] {
            o.insert(
                key.into(),
                json!(crate::chat::context::defaults_on(settings, key)),
            );
        }
        use crate::dev::context::{EMBEDDING_KEY, embedding_setting};
        o.insert(EMBEDDING_KEY.into(), json!(embedding_setting(settings)));
        o.insert(
            crate::dev::code_checks::KEY.into(),
            crate::dev::code_checks::public(settings),
        );
        use crate::dev::effort::{self, Effort};
        o.insert(
            effort::DEFAULT_KEY.into(),
            json!(
                settings
                    .get(effort::DEFAULT_KEY)
                    .and_then(JsonValue::as_str)
                    .and_then(Effort::parse)
                    .unwrap_or_default()
                    .id()
            ),
        );
        o.insert(
            effort::CHATS_KEY.into(),
            settings
                .get(effort::CHATS_KEY)
                .map(JsonValue::to_serde_json)
                .unwrap_or_else(|| json!({})),
        );
        let detail = settings
            .get(effort::DETAIL_KEY)
            .and_then(JsonValue::as_str)
            .filter(|v| effort::DETAILS.contains(v))
            .unwrap_or(
                if settings.get("showReasoning").and_then(JsonValue::as_bool) == Some(true) {
                    "thinking"
                } else {
                    "normal"
                },
            );
        o.insert(effort::DETAIL_KEY.into(), json!(detail));
        o.insert(
            "defaultPermissionMode".into(),
            json!(crate::permissions::mode::Mode::default_for(settings).id()),
        );
        o.insert(
            "trustedTestProjects".into(),
            json!(crate::permissions::mode::trusted_projects(settings)),
        );
        // S12b: the appearance, checked again (a hand-edited file).
        o.insert(
            APPEARANCE.to_owned(),
            appearance::clean(&appearance_raw(settings)),
        );
        for (key, ..) in FOLDER_SETTINGS {
            o.insert(key.to_owned(), Value::from(folder_setting(settings, key)));
        }
    }
    // S9: the Local AI switches this system fixes, reported with their value and the reason
    // (nothing on Windows, so its reply is unchanged).
    if let Some(ai) = v.get_mut(LOCAL_AI).and_then(Value::as_object_mut) {
        let mut fixed = serde_json::Map::new();
        for (key, value, why) in crate::local_ai::FIXED_SWITCHES {
            ai.insert((*key).to_owned(), Value::Bool(*value));
            fixed.insert((*key).to_owned(), Value::from(*why));
        }
        if !fixed.is_empty() {
            ai.insert("fixed".to_owned(), Value::Object(fixed));
        }
    }
    let (_, refused) = crate::dev::policy::split_allowed(&stored_folders(settings));
    // Review 03 F7/R9 (stage S2a): the page's one source for "is Developer mode on".
    if let Some(o) = v.as_object_mut() {
        o.insert(
            "developer".to_owned(),
            crate::dev::policy::developer_state(settings.mode(), &stored_folders(settings)),
        );
    }
    // Only when there are some, so the usual reply is unchanged.
    if !refused.is_empty()
        && let Some(o) = v.as_object_mut()
    {
        o.insert(
            "refusedFolders".to_owned(),
            Value::Array(
                refused
                    .into_iter()
                    .map(|r| json!({ "path": r.path, "reason": r.reason }))
                    .collect(),
            ),
        );
    }
    v
}

/// LOCAL's model details (`/api/models/details`), camelCase as LOCAL's page reads them.
pub fn details_json(d: &ModelDetails) -> Value {
    json!({
        "name": d.name,
        "family": d.family,
        "parameterSize": d.parameter_size,
        "quantization": d.quantization,
        "format": d.format,
        "maxContext": d.max_context,
        "configuredContext": d.configured_context,
        "parameters": d.parameters,
        "capabilities": d.capabilities,
        "vision": d.vision,
        "tools": d.tools,
        "thinking": d.thinking,
        "knownSha256": Value::Null,
        "contextBudget": Value::Null,
        "cardDefaults": {},
        // H1: the tool profiles, and the one Ollama's metadata picks for this model.
        "toolProfiles": model_profiles::families_json(d),
        "note": Value::Null,
        // Observatory's own: for the model picker's memory estimate.
        "shape": d.shape,
    })
}

pub struct SettingsService {
    store: Arc<SettingsStore>,
    /// S12b: theme and profile files (the folder and file dialogs, Rust only); none in tests
    /// that don't need them.
    files: Option<appearance::Files>,
    /// The loopback client directly, not `InferenceProvider`: Settings only manages models
    /// (checks a chosen model exists, shows its details, lists and unloads loaded ones) and
    /// never runs inference. The chat and side chat go through the provider (D21).
    client: OllamaClient,
}

pub(crate) fn public_for_store(store: &SettingsStore, settings: &Settings) -> Value {
    let mut value = public_with_refused(settings);
    for kind in remote_ollama::Kind::ALL {
        if let Some(config) = remote_ollama::Config::of(kind, settings) {
            value[kind.key()]["approved"] = json!(config.approved(store));
            value[kind.key()]["workspace"] = config.workspace_status(store, settings);
        }
    }
    value
}

impl SettingsService {
    pub fn new(store: Arc<SettingsStore>, client: OllamaClient) -> Self {
        Self {
            store,
            client,
            files: None,
        }
    }

    /// S12b: theme and profile files go through `files` (the folder and file dialogs).
    pub fn with_files(mut self, files: appearance::Files) -> Self {
        self.files = Some(files);
        self
    }

    fn public(&self, settings: &Settings) -> Value {
        public_for_store(&self.store, settings)
    }

    pub fn save_remote_ollama(
        &self,
        value: &Value,
        confirm: impl Fn(
            &crate::permissions::confirm::ConfirmPrompt,
        ) -> crate::permissions::confirm::Confirmation,
    ) -> Result<Value, String> {
        self.save_connection(remote_ollama::Kind::Ollama, value, confirm)
    }

    /// Stage 7: the same for a server that speaks the OpenAI chat API.
    pub fn save_compatible_server(
        &self,
        value: &Value,
        confirm: impl Fn(
            &crate::permissions::confirm::ConfirmPrompt,
        ) -> crate::permissions::confirm::Confirmation,
    ) -> Result<Value, String> {
        self.save_connection(remote_ollama::Kind::Compatible, value, confirm)
    }

    fn save_connection(
        &self,
        kind: remote_ollama::Kind,
        value: &Value,
        confirm: impl Fn(
            &crate::permissions::confirm::ConfirmPrompt,
        ) -> crate::permissions::confirm::Confirmation,
    ) -> Result<Value, String> {
        let settings = if value.get("workspaceCapability").is_some() {
            let fields = body_object(value)?;
            only_keys(fields, &["address", "workspaceCapability", "allow"])?;
            let capability = value["workspaceCapability"]
                .as_str()
                .and_then(crate::permissions::model::Capability::parse)
                .ok_or("Unknown workspace capability.")?;
            let origin = value["address"].as_str().ok_or("Missing address.")?;
            remote_ollama::save_workspace_for(
                kind,
                &self.store,
                origin,
                capability,
                boolean(&value["allow"], "Allow workspace access")?,
                confirm,
            )?
        } else {
            match kind {
                remote_ollama::Kind::Ollama => remote_ollama::save(&self.store, value, confirm)?,
                remote_ollama::Kind::Compatible => {
                    remote_ollama::save_server(&self.store, value, confirm)?
                }
            }
        };
        Ok(self.public(&settings))
    }

    /// The cleaned settings, in LOCAL's shape. When something is wrong with `settings.json`
    /// itself (S1a), `fileState` says what: `{readOnly, problem, setAside}` (see
    /// [`file_state_json`]). It is left out when the file is fine.
    pub fn get(&self) -> Result<Value, String> {
        let mut v = self
            .store
            .get()
            .map(|s| self.public(&s))
            .map_err(store_error)?;
        if let Some(state) = self.file_state()?
            && let Some(o) = v.as_object_mut()
        {
            o.insert("fileState".to_owned(), state);
        }
        Ok(v)
    }

    /// `settings.json`'s state for the page, or `None` when it is fine.
    pub fn file_state(&self) -> Result<Option<Value>, String> {
        let state = self.store.file_state().map_err(store_error)?;
        Ok((!state.is_fine()).then(|| file_state_json(&state, self.store.file())))
    }

    /// LOCAL's `POST /api/settings`: a partial update. Every field is checked before anything
    /// is saved; a model must be installed and local.
    pub fn save(&self, body: &Value) -> Result<Value, String> {
        let body = body_object(body)?;
        only_keys(
            body,
            &[
                "theme",
                "systemPrompt",
                "showReasoning",
                crate::dev::effort::DEFAULT_KEY,
                crate::dev::effort::DETAIL_KEY,
                "model",
                "mode",
                "maxLookups",
                crate::dev::commands::LIMITS,
                crate::knowledge::limits::KEY,
                crate::memory::settings::KEY,
                crate::dev::context::EMBEDDING_KEY,
                crate::dev::context::EMBEDDING_CPU_KEY,
                crate::chat::context::AUTO_COMPACT_KEY,
                crate::dev::code_checks::KEY,
                ASK_BEFORE_LOOKUP,
                // H2: how file changes are approved (a raise is refused here, see below).
                crate::permissions::model::EDIT_APPROVAL_KEY,
                INTERFACE,
                MODELS_FOLDER_KEY,
                LOCAL_FOLDER_KEY,
                // S8a: the setup and the Local AI switches (`lastBackupAt` is the core's own).
                LOCAL_AI,
                SETUP,
                BACKUP_REMINDER,
                // S8b: the update choices.
                UPDATES,
                // S12b: the custom theme, custom CSS, saved themes and profiles.
                APPEARANCE,
                "energyCostPerKwh",
                crate::game_mode::ENABLED,
                crate::game_mode::UNLOAD,
            ],
        )?;
        let mut changes: Vec<(&str, JsonValue)> = Vec::new();
        let check_key = crate::dev::code_checks::KEY;
        if let Some(value) = body.get(check_key) {
            changes.push((check_key, crate::dev::code_checks::validate(value)?));
        }
        let embedding_key = crate::dev::context::EMBEDDING_KEY;
        if let Some(value) = body.get(embedding_key) {
            let name = value
                .as_str()
                .ok_or("Enter an embedding model name.")?
                .trim();
            if name.len() > 160
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-/:".contains(&c))
            {
                return Err(
                    "Enter an Ollama model name, or leave it blank to use the default.".into(),
                );
            }
            if crate::local_ai::names::is_cloud(name) {
                return Err(
                    "Cloud models run on someone else's computer. Choose a local embedding model."
                        .into(),
                );
            }
            let name = if name.eq_ignore_ascii_case("off") {
                "off"
            } else {
                name
            };
            changes.push((embedding_key, JsonValue::from(name)));
        }
        for (key, label) in [
            (
                crate::chat::context::AUTO_COMPACT_KEY,
                "Automatic compaction",
            ),
            (
                crate::dev::context::EMBEDDING_CPU_KEY,
                "Run workspace embeddings on the CPU",
            ),
            (crate::game_mode::ENABLED, "Game mode"),
            (crate::game_mode::UNLOAD, "Unload models in Game mode"),
        ] {
            if let Some(value) = body.get(key) {
                boolean(value, label)?;
                changes.push((key, value.clone().into()));
            }
        }
        if let Some(rate) = body.get("energyCostPerKwh") {
            if !rate.is_null() {
                number(rate, "Electricity price per kWh", 0.0, 10000.0, false)?;
            }
            changes.push(("energyCostPerKwh", rate.clone().into()));
        }
        for (key, allowed) in [
            (
                crate::dev::effort::DEFAULT_KEY,
                &["low", "medium", "high"][..],
            ),
            (
                crate::dev::effort::DETAIL_KEY,
                &crate::dev::effort::DETAILS[..],
            ),
        ] {
            if let Some(v) = body.get(key) {
                one_of(v, allowed, key)?;
                changes.push((key, v.clone().into()));
            }
        }
        for (key, label, example) in FOLDER_SETTINGS {
            if let Some(v) = body.get(key) {
                changes.push((key, folder_change(v, label, example)?));
            }
        }
        if let Some(v) = body.get(ASK_BEFORE_LOOKUP) {
            boolean(v, "Ask before each lookup")?;
            changes.push((ASK_BEFORE_LOOKUP, v.clone().into()));
        }
        if let Some(v) = body.get(crate::permissions::model::EDIT_APPROVAL_KEY) {
            let ids: Vec<&str> = crate::permissions::model::ALL_EDIT_APPROVALS
                .iter()
                .map(|a| a.id())
                .collect();
            one_of(v, &ids, "Edit approval")?;
            changes.push((
                crate::permissions::model::EDIT_APPROVAL_KEY,
                v.clone().into(),
            ));
        }
        let interface = body.get(INTERFACE).map(interface_changes).transpose()?;
        let local_ai = body.get(LOCAL_AI).map(local_ai_changes).transpose()?;
        let updates = body.get(UPDATES).map(updates_changes).transpose()?;
        let appearance = body
            .get(APPEARANCE)
            .map(appearance::appearance_changes)
            .transpose()?;
        if let Some(v) = body.get(SETUP) {
            changes.push((SETUP, setup_value(v)?));
        }
        if let Some(v) = body.get(BACKUP_REMINDER) {
            one_of(v, &BACKUP_REMINDERS, "Backup reminder")?;
            changes.push((BACKUP_REMINDER, v.clone().into()));
        }
        if let Some(v) = body.get("mode") {
            one_of(v, &["chat", "developer"], "Mode")?;
            changes.push(("mode", v.clone().into()));
        }
        if let Some(v) = body.get(crate::dev::commands::LIMITS) {
            changes.push((
                crate::dev::commands::LIMITS,
                crate::dev::commands::validate_limits(v)?.into(),
            ));
        }
        if let Some(v) = body.get(crate::knowledge::limits::KEY) {
            changes.push((
                crate::knowledge::limits::KEY,
                crate::knowledge::limits::validate(v)?.into(),
            ));
        }
        if let Some(v) = body.get(crate::memory::settings::KEY) {
            changes.push((
                crate::memory::settings::KEY,
                crate::memory::settings::validate(v)?.into(),
            ));
        }
        if let Some(v) = body.get("maxLookups") {
            number(v, "Lookups per reply", 1.0, 50.0, true)?;
            changes.push(("maxLookups", v.clone().into()));
        }
        if let Some(v) = body.get("theme") {
            // S12b: the presets join system, dark and light.
            one_of(v, &appearance::THEMES, "Theme")?;
            changes.push(("theme", v.clone().into()));
        }
        if let Some(v) = body.get("systemPrompt") {
            text(v, "Custom instructions", MAX_SYSTEM_PROMPT_CHARS, true)?;
            changes.push(("systemPrompt", v.clone().into()));
        }
        if let Some(v) = body.get("showReasoning") {
            boolean(v, "Show reasoning")?;
            changes.push(("showReasoning", v.clone().into()));
        }
        if body.contains_key("model") {
            let name = model_name(body.get("model"))?;
            let settings = self.store.get().map_err(store_error)?;
            Destination::from_id(&self.store, &settings, &self.client, &name)?.details(&name)?;
            changes.push(("model", name.into()));
        }
        // S2b (03 F4): this command may only keep or lower permissions. Checked against the
        // file inside the update, so nothing can slip in between the check and the write.
        let mut refused: Result<(), String> = Ok(());
        let settings = self
            .store
            .update(|s| {
                refused = crate::permissions::service::refuse_raise_in_settings(s, body);
                if refused.is_err() {
                    return;
                }
                for (key, value) in changes {
                    s.set(key, value);
                }
                if let Some(partial) = interface {
                    // Merged into the cleaned current choices, so the file holds every key.
                    let mut ui = s.interface();
                    for (key, value) in partial {
                        ui.insert(key, value);
                    }
                    s.set(INTERFACE, ui);
                }
                if let Some(partial) = local_ai {
                    let mut ai = s.local_ai();
                    for (key, value) in partial {
                        ai.insert(key, value);
                    }
                    s.set(LOCAL_AI, ai);
                }
                if let Some(partial) = updates {
                    let mut u = s.updates();
                    for (key, value) in partial {
                        u.insert(key, value);
                    }
                    s.set(UPDATES, u);
                }
                if let Some(partial) = appearance {
                    // Merged into the checked current object, so the file holds every key.
                    let mut a = appearance::clean(&appearance_raw(s));
                    if let Some(o) = a.as_object_mut() {
                        for (key, value) in partial {
                            o.insert(key, value);
                        }
                        if o.get("customCss") == Some(&Value::from("")) {
                            o.insert("customCssOn".to_owned(), Value::Bool(false));
                        }
                    }
                    s.set(APPEARANCE, JsonValue::from(a));
                }
            })
            .map_err(store_error)?;
        refused?;
        Ok(self.public(&settings))
    }

    /// LOCAL's `POST /api/settings/model`: one model's thinking switch and generation options.
    /// An option set to `null` goes back to the model's own value; `reset` clears every option
    /// but keeps the thinking choice. `pinned` keeps the model at the top of the Chat page's
    /// model picker (Observatory's own; off by default, and `false` removes it).
    pub fn save_model(&self, body: &Value) -> Result<Value, String> {
        let body = body_object(body)?;
        only_keys(
            body,
            &[
                "model",
                "think",
                "options",
                "reset",
                TOOLS_KEY,
                "effort",
                "effortPatch",
                "pinned",
            ],
        )?;
        let pinned = body
            .get("pinned")
            .map(|v| boolean(v, "Pinned"))
            .transpose()?;
        let effort = body
            .get("effort")
            .map(|v| {
                if v.is_null() {
                    Ok(None)
                } else {
                    crate::dev::effort::validate_overrides(v, false).map(Some)
                }
            })
            .transpose()?;
        let effort_patch = body
            .get("effortPatch")
            .map(|v| crate::dev::effort::validate_overrides(v, true))
            .transpose()?;
        if effort.is_some() && effort_patch.is_some() {
            return Err("Choose either an effort replacement or an effort patch.".into());
        }
        // H1: the tool profile's overrides (`null` for the whole object resets them all).
        let tools = match body.get(TOOLS_KEY) {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v) => Some(Some(model_profiles::check_changes(v)?)),
        };
        let model = model_name(body.get("model"))?;
        let think = body
            .get("think")
            .map(|v| {
                if v.is_null() {
                    Ok(None)
                } else {
                    boolean(v, "Thinking").map(Some)
                }
            })
            .transpose()?;
        let mut options: Vec<(String, Option<f64>)> = Vec::new();
        if let Some(v) = body.get("options") {
            let Some(list) = v.as_object() else {
                return Err("options must be an object".to_owned());
            };
            for (key, value) in list {
                let Some(&(_, min, max, integer)) = OPTION_LIMITS.iter().find(|(k, ..)| k == key)
                else {
                    return Err(format!("Unknown option: {key}"));
                };
                let n = if value.is_null() {
                    None
                } else {
                    Some(number(value, key, min, max, integer)?)
                };
                options.push((key.clone(), n));
            }
        }
        let reset = body
            .get("reset")
            .map(|v| boolean(v, "reset"))
            .transpose()?
            .unwrap_or(false);
        let settings = self
            .store
            .update(|s| {
                let per = s.per_model_mut();
                let existing = per.get(&model).and_then(JsonValue::as_object).cloned();
                let mut prefs = if reset {
                    // Reset is the generation options' reset: thinking and tool use stay.
                    let mut p = JsonObject::new();
                    for key in ["think", TOOLS_KEY, "effort", "pinned"] {
                        if let Some(t) = existing.as_ref().and_then(|e| e.get(key)) {
                            p.insert(key, t.clone());
                        }
                    }
                    p
                } else {
                    existing.unwrap_or_default()
                };
                let mut opts = if reset {
                    JsonObject::new()
                } else {
                    prefs
                        .get("options")
                        .and_then(JsonValue::as_object)
                        .cloned()
                        .unwrap_or_default()
                };
                // LOCAL sets `options` before `think`, which decides their order in the file.
                prefs.insert("options", JsonObject::new());
                match think {
                    Some(Some(t)) => {
                        prefs.insert("think", t);
                    }
                    Some(None) => {
                        prefs.remove("think");
                    }
                    None => {}
                }
                for (key, value) in options {
                    if key == "num_ctx" {
                        prefs.remove(crate::models::fit::MODEL);
                    }
                    match value {
                        None => {
                            opts.remove(&key);
                        }
                        Some(n) => {
                            opts.insert(key, JsonValue::from(js_number(n)));
                        }
                    }
                }
                prefs.insert("options", opts);
                if let Some(change) = tools {
                    let now = change.and_then(|changes| {
                        model_profiles::apply_changes(prefs.get(TOOLS_KEY), changes)
                    });
                    match now {
                        Some(o) => {
                            prefs.insert(TOOLS_KEY, o);
                        }
                        None => {
                            prefs.remove(TOOLS_KEY);
                        }
                    }
                }
                match effort {
                    Some(Some(v)) => {
                        prefs.insert("effort", v);
                    }
                    Some(None) => {
                        prefs.remove("effort");
                    }
                    None => {}
                }
                if let Some(patch) = effort_patch {
                    let merged = crate::dev::effort::patch_overrides(prefs.get("effort"), &patch);
                    if merged.is_empty() {
                        prefs.remove("effort");
                    } else {
                        prefs.insert("effort", merged);
                    }
                }
                match pinned {
                    Some(true) => {
                        prefs.insert("pinned", true);
                    }
                    Some(false) => {
                        prefs.remove("pinned");
                    }
                    None => {}
                }
                per.insert(model, prefs);
            })
            .map_err(store_error)?;
        Ok(self.public(&settings))
    }

    // ---- S12b: profiles and theme or profile files ----------------------------------------

    /// The built-in profiles: `{ builtIn: [{ id, name, description, tip, settings }] }`.
    pub fn profiles(&self) -> Value {
        json!({ "builtIn": appearance::built_in_json() })
    }

    /// What applying `profile` (`{ builtIn: id }` or a profile) would change:
    /// `{ name, tip, changes: [{ key, label, from, to }], undo }`. Nothing is saved.
    pub fn profile_preview(&self, profile: &Value) -> Result<Value, String> {
        let p = appearance::profile_from_request(profile)?;
        let current = self.get()?;
        let plan = appearance::plan(&current, &p["settings"]);
        Ok(json!({
            "name": p["name"], "tip": p.get("tip").cloned().unwrap_or(json!("")),
            "changes": plan.changes, "undo": plan.undo,
        }))
    }

    /// Applies `profile` through the normal save (every check runs again). Returns
    /// `{ settings, changes, undo }`; saving `undo` with `settings_save` puts back exactly what
    /// it changed.
    pub fn profile_apply(&self, profile: &Value) -> Result<Value, String> {
        let p = appearance::profile_from_request(profile)?;
        let current = self.get()?;
        let plan = appearance::plan(&current, &p["settings"]);
        let settings = if plan.apply.is_empty() {
            current
        } else {
            self.save(&Value::Object(plan.apply))?
        };
        Ok(json!({ "settings": settings, "changes": plan.changes, "undo": plan.undo }))
    }

    /// Saves a theme or profile as a file in a folder the owner picks.
    pub fn file_export(&self, kind: &str, item: &Value) -> Result<Value, String> {
        let kind = appearance::FileKind::parse(kind)?;
        self.files
            .as_ref()
            .ok_or("Saving files is not available here")?
            .export(kind, item)
    }

    /// Reads a theme or profile file the owner picks (checked; nothing is saved).
    pub fn file_import(&self, kind: &str) -> Result<Value, String> {
        let kind = appearance::FileKind::parse(kind)?;
        self.files
            .as_ref()
            .ok_or("Opening files is not available here")?
            .import(kind)
    }

    /// LOCAL's `/api/models/details`: what the Model and Generation sections show.
    pub fn model_details(&self, name: &str) -> Result<Value, String> {
        let settings = self.store.get().map_err(store_error)?;
        let destination = Destination::from_id(&self.store, &settings, &self.client, name)?;
        let mut details = destination.details(name)?;
        details.name = name.to_owned();
        let mut value = details_json(&details);
        let setup = resolve_setup(&settings, details);
        value["effortLevels"] = json!(
            crate::dev::effort::Effort::ALL
                .map(|level| level.bundle(&settings, name, &setup.tools).json())
        );
        let mut defaults = settings.clone();
        if let Some(JsonValue::Object(prefs)) = defaults.per_model_mut().get_mut(name) {
            prefs.remove("effort");
            prefs.remove("think");
        }
        value["effortDefaults"] = json!(
            crate::dev::effort::Effort::ALL
                .map(|level| level.bundle(&defaults, name, &setup.tools).json())
        );
        Ok(value)
    }

    /// LOCAL's `/api/models/loaded`: models Ollama has in memory now.
    pub fn loaded(&self) -> Result<Value, String> {
        let models = self.client.loaded_models().map_err(|e| e.message)?;
        Ok(Value::Array(
            models
                .into_iter()
                .map(|m| {
                    json!({
                        "name": m.name,
                        "size": m.size,
                        "sizeVram": m.size_vram,
                        "contextLength": m.context_length,
                        "expiresAt": m.expires_at,
                    })
                })
                .collect(),
        ))
    }

    /// LOCAL's `/api/models/unload`: frees one model's memory. Never loads anything.
    pub fn unload(&self, name: &str) -> Result<bool, String> {
        remote_ollama::server_refusal(name, "This model can't be unloaded from here.")?;
        let settings = self.store.get().map_err(store_error)?;
        let destination = Destination::from_id(&self.store, &settings, &self.client, name)?;
        destination
            .provider()
            .unload(remote_ollama::model_name(name))
            .map_err(|e| e.message)?;
        Ok(true)
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
