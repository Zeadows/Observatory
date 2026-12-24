//! Plug-ins as stored: `mcpServers` in `settings.json`. Every entry is checked each time it is
//! read; one that does not fit is left out (never repaired on disk), and anything unknown about
//! a tool counts as the strictest choice (off, "Not sure").

use super::seal::SealKey;
use crate::permissions::confirm::{MAX_SHOWN_LINES, shown_lines};
use crate::permissions::model::Capability;
use observatory_chats::{JsonValue, Settings};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// Observatory's own settings key. `settings_save` refuses it: only the commands in
/// [`super::bridge`] change it.
pub const KEY: &str = "mcpServers";

pub const MAX_SERVERS: usize = 20;
/// The most tools one plug-in may list.
pub const MAX_TOOLS: usize = 1000;
/// The longest tool name (the protocol allows more; the model's side does not).
pub const MAX_TOOL_NAME: usize = 64;
/// The longest path, so the confirmation always shows all of it.
pub const MAX_PATH: usize = 240;
const MAX_NAME: usize = 40;
const MAX_ID: usize = 20;
const MAX_ENV: usize = 16;
/// A tool's description as kept for the setup page.
const KEPT_DESCRIPTION: usize = 300;

pub const DEFAULT_TIMEOUT: u64 = crate::permissions::engine::TOOL_TIMEOUT.as_secs();
pub const MAX_TIMEOUT: u64 = 120;
pub const MIN_TIMEOUT: u64 = 5;

/// What you said a tool does. Decides which rules apply to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    Read,
    Write,
    Execute,
    Network,
    /// The default. Always asks.
    #[default]
    NotSure,
}

pub const KINDS: [Kind; 5] = [
    Kind::Read,
    Kind::Write,
    Kind::Execute,
    Kind::Network,
    Kind::NotSure,
];

impl Kind {
    pub fn id(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Execute => "execute",
            Self::Network => "network",
            Self::NotSure => "notSure",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        KINDS.into_iter().find(|k| k.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "Reads",
            Self::Write => "Changes files or data",
            Self::Execute => "Runs programs",
            Self::Network => "Uses the network",
            Self::NotSure => "Not sure",
        }
    }

    pub fn capability(self) -> Option<Capability> {
        match self {
            Self::Read => Some(Capability::Read),
            Self::Write => Some(Capability::Write),
            Self::Execute => Some(Capability::Execute),
            Self::Network => Some(Capability::Network),
            Self::NotSure => None,
        }
    }
}

/// Whether a tool is offered, and whether each call asks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolSetting {
    #[default]
    Off,
    Ask,
    Allow,
}

impl ToolSetting {
    pub fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Ask => "ask",
            Self::Allow => "allow",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        [Self::Off, Self::Ask, Self::Allow]
            .into_iter()
            .find(|s| s.id() == id)
    }
}

/// One tool as you set it up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tool {
    pub setting: ToolSetting,
    pub kind: Kind,
    /// SHA-256 of the definition (name, description, input, hints) you saw when you set it.
    pub fingerprint: String,
    /// The start of its description, untrusted text for the setup page.
    pub description: String,
    /// The definition changed since: it was switched off and needs another look.
    pub changed: bool,
    /// The plug-in itself says the tool can change things. Only ever makes it stricter.
    pub says_changes: bool,
    /// The plug-in itself says the tool reaches other systems. Only ever makes it stricter.
    pub says_network: bool,
    /// How long its definition is as sent to the model (what it costs in every request).
    pub chars: usize,
}

impl Tool {
    /// The kind used for decisions: a hint from the plug-in can make it stricter, never looser.
    pub fn effective_kind(&self) -> Kind {
        match self.kind {
            Kind::Read | Kind::Network if self.says_changes => Kind::Write,
            Kind::Read if self.says_network => Kind::Network,
            kind => kind,
        }
    }

    /// The setting used for decisions: "Not sure" always asks.
    pub fn effective_setting(&self) -> ToolSetting {
        match self.setting {
            ToolSetting::Allow if self.kind == Kind::NotSure => ToolSetting::Ask,
            setting => setting,
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "setting": self.setting.id(),
            "kind": self.kind.id(),
            "fingerprint": self.fingerprint,
            "description": self.description,
            "changed": self.changed,
            "saysChanges": self.says_changes,
            "saysNetwork": self.says_network,
            "chars": self.chars,
        })
    }

    fn from_json(v: &Value) -> Self {
        let text = |k: &str| v[k].as_str().unwrap_or_default();
        Self {
            setting: ToolSetting::parse(text("setting")).unwrap_or_default(),
            kind: Kind::parse(text("kind")).unwrap_or_default(),
            fingerprint: text("fingerprint").chars().take(64).collect(),
            description: kept_description(text("description")),
            changed: v["changed"] == json!(true),
            says_changes: v["saysChanges"] == json!(true),
            says_network: v["saysNetwork"] == json!(true),
            chars: v["chars"]
                .as_u64()
                .and_then(|n| n.try_into().ok())
                .unwrap_or(0),
        }
    }
}

pub fn kept_description(text: &str) -> String {
    let mut out = clean_text(text);
    cut_text(&mut out, KEPT_DESCRIPTION);
    out
}

/// What a text that was shortened ends in, on the page and for the model.
pub const CUT: &str = "… [cut]";

/// Shortens `text` to `max` characters, the mark included. Returns how long it was, if so.
pub fn cut_text(text: &mut String, max: usize) -> Option<usize> {
    let chars = text.chars().count();
    (chars > max).then(|| {
        *text = text
            .chars()
            .take(max - CUT.chars().count())
            .chain(CUT.chars())
            .collect();
        chars
    })
}

/// Untrusted text for display: one line, no control or invisible direction characters.
pub fn clean_text(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !crate::dev::commands::is_format(*c))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// One program file and the hash it had when you confirmed it (empty before that).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pinned {
    pub path: String,
    pub sha256: String,
}

/// One plug-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub id: String,
    pub name: String,
    pub program: Pinned,
    /// For an interpreter: the script it runs, passed as the first argument and checked too.
    pub script: Option<Pinned>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub enabled: bool,
    pub timeout_secs: u64,
    pub tools: BTreeMap<String, Tool>,
    /// A file no longer matched its hash: which, and the hash found.
    pub changed_file: Option<Pinned>,
    /// It said you had confirmed it (or let a tool run without asking) but had no valid seal, so
    /// it is switched off until you confirm it here.
    pub unsealed: bool,
}

impl Server {
    /// Whether what runs can't be tied to the checked files, and why (see [`unverified_reason`]).
    pub fn unverified(&self) -> Option<&'static str> {
        unverified_reason(
            &self.program.path,
            self.script.as_ref().map(|s| s.path.as_str()),
            self.env.keys().map(String::as_str),
        )
    }

    /// Everything a confirmation covered, as one text to seal. JSON, so no value can pass for
    /// two or for its neighbour.
    fn confirmed(&self) -> String {
        json!([
            "observatory plug-in 1",
            self.id,
            self.name,
            self.program.path,
            self.program.sha256,
            self.script.as_ref().map(|s| [&s.path, &s.sha256]),
            self.args,
            self.env,
            self.enabled,
            self.tools
                .iter()
                .filter(|(_, t)| t.setting == ToolSetting::Allow)
                .map(|(name, t)| json!([
                    name,
                    t.kind.id(),
                    t.fingerprint,
                    t.says_changes,
                    t.says_network
                ]))
                .collect::<Vec<_>>(),
        ])
        .to_string()
    }

    /// Whether it claims anything only a confirmation can give: a hash too, which is shown as
    /// the file confirmed before.
    fn claims(&self) -> bool {
        self.enabled
            || !self.program.sha256.is_empty()
            || self.script.as_ref().is_some_and(|s| !s.sha256.is_empty())
            || self.tools.values().any(|t| t.setting == ToolSetting::Allow)
    }

    /// The entry as it counts: with a claim and no valid seal it is off, no file was confirmed
    /// and every tool asks.
    fn checked(mut self, seal: &str, key: &SealKey) -> Self {
        if self.claims() && !key.holds(&self.confirmed(), seal) {
            self.enabled = false;
            self.unsealed = true;
            self.changed_file = None;
            self.program.sha256.clear();
            if let Some(script) = &mut self.script {
                script.sha256.clear();
            }
            for tool in self.tools.values_mut() {
                if tool.setting == ToolSetting::Allow {
                    tool.setting = ToolSetting::Ask;
                }
            }
        }
        self
    }

    /// Two entries that would run the same thing.
    pub fn same_launch(&self, other: &Self) -> bool {
        self.program.path == other.program.path
            && self.script.as_ref().map(|s| &s.path) == other.script.as_ref().map(|s| &s.path)
            && self.args == other.args
            && self.env == other.env
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "path": self.program.path,
            "sha256": self.program.sha256,
            "script": self.script.as_ref().map(|s| json!({"path": s.path, "sha256": s.sha256})),
            "args": self.args,
            "env": self.env,
            "enabled": self.enabled,
            "timeoutSecs": self.timeout_secs,
            "unsealed": self.unsealed,
            "changedFile": self
                .changed_file
                .as_ref()
                .map(|s| json!({"path": s.path, "sha256": s.sha256})),
            "tools": self
                .tools
                .iter()
                .map(|(n, t)| (n.clone(), t.to_json()))
                .collect::<Map<String, Value>>(),
        })
    }

    /// A stored entry, or `None` when any part of it is missing or not allowed.
    fn from_json(v: &Value, key: &SealKey) -> Option<Self> {
        let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_owned();
        let pinned = |v: &Value| Pinned {
            path: text(v, "path"),
            sha256: text(v, "sha256"),
        };
        let server = Self {
            id: text(v, "id"),
            name: text(v, "name"),
            program: pinned(v),
            script: v["script"].is_object().then(|| pinned(&v["script"])),
            args: v["args"]
                .as_array()?
                .iter()
                .map(|a| a.as_str().map(str::to_owned))
                .collect::<Option<_>>()?,
            env: match &v["env"] {
                Value::Null => BTreeMap::new(),
                env => env
                    .as_object()?
                    .iter()
                    .map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .collect::<Option<_>>()?,
            },
            enabled: v["enabled"] == json!(true),
            timeout_secs: v["timeoutSecs"]
                .as_u64()
                .unwrap_or(DEFAULT_TIMEOUT)
                .clamp(MIN_TIMEOUT, MAX_TIMEOUT),
            tools: v["tools"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(n, _)| valid_tool_name(n))
                .take(MAX_TOOLS)
                .map(|(n, t)| (n.clone(), Tool::from_json(t)))
                .collect(),
            changed_file: v["changedFile"]
                .is_object()
                .then(|| pinned(&v["changedFile"])),
            unsealed: v["unsealed"] == json!(true),
        };
        if !valid_id(&server.id) || check(&server).is_err() {
            return None;
        }
        let server = server.checked(v["seal"].as_str().unwrap_or_default(), key);
        // Enabled only with a hash for everything that is checked.
        let hashed = valid_hash(&server.program.sha256)
            && server.script.as_ref().is_none_or(|s| valid_hash(&s.sha256));
        Some(Self {
            enabled: server.enabled && hashed,
            ..server
        })
    }
}

fn valid_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_TOOL_NAME
        && !name
            .chars()
            .any(|c| c.is_control() || crate::dev::commands::is_format(c))
}

/// Programs known to be only a launcher: the code they run is in another folder.
/// `uv tool install` makes such a file for the offline library.
const LAUNCHERS: [&str; 1] = ["openzim-mcp"];
/// Environment names that make a program load or run other code (compared without case).
const LOADERS: [&str; 34] = [
    "BASH_ENV",
    "CLASSPATH",
    "CORECLR_ENABLE_PROFILING",
    "CORECLR_PROFILER",
    "CORECLR_PROFILER_PATH",
    "COR_ENABLE_PROFILING",
    "COR_PROFILER",
    "COR_PROFILER_PATH",
    "DOTNET_ADDITIONAL_DEPS",
    "DOTNET_ROOT",
    "DOTNET_SHARED_STORE",
    "DOTNET_STARTUP_HOOKS",
    "DYLD_INSERT_LIBRARIES",
    "DYLD_LIBRARY_PATH",
    "JAVA_TOOL_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "LD_AUDIT",
    "LD_LIBRARY_PATH",
    "LD_PRELOAD",
    "LUA_CPATH",
    "LUA_INIT",
    "LUA_PATH",
    "NODE_OPTIONS",
    "NODE_PATH",
    "PATH",
    "PERL5LIB",
    "PERL5OPT",
    "PHPRC",
    "PYTHONHOME",
    "PYTHONPATH",
    "PYTHONSTARTUP",
    "RUBYLIB",
    "RUBYOPT",
    "_JAVA_OPTIONS",
];
/// Package runners: they download the code they run, so no file here says what will run.
const RUNNERS: [&str; 16] = [
    "npx", "npx-cli", "npm", "npm-cli", "pnpm", "pnpx", "yarn", "bunx", "bun", "uvx", "uv", "uvw",
    "pipx", "deno", "dotnet", "docker",
];
/// Interpreters: without a script chosen here, the code they run is not checked.
const INTERPRETERS: [&str; 12] = [
    "python", "pythonw", "py", "node", "ruby", "perl", "php", "java", "javaw", "lua", "podman",
    "tsx",
];

fn stem(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| stem)
        .to_ascii_lowercase()
}

pub const RUNNER_NOTE: &str = "This is a package runner: it downloads the code it runs. That code isn’t pinned, and Observatory can’t check it.";
pub const NO_SCRIPT_NOTE: &str = "This program runs code from somewhere else, and no script was chosen, so Observatory can’t check what it runs.";

pub const LAUNCHER_NOTE: &str = "This program is only a launcher: the code it runs is in another folder, and Observatory doesn’t check that code.";
pub const LOADER_NOTE: &str =
    "Its environment names other code to load or run, and Observatory doesn’t check that code.";
/// What the hashes cover, said wherever they are shown.
pub const ONLY_THESE_FILES: &str =
    "Only these files are checked, not the libraries or scripts they load.";

/// Why a plug-in is marked "unverified", or `None`. Known names only: no note is no promise.
pub fn unverified_reason<'a>(
    program: &str,
    script: Option<&str>,
    mut env: impl Iterator<Item = &'a str>,
) -> Option<&'static str> {
    let program = stem(program);
    if RUNNERS.contains(&program.as_str())
        || script.is_some_and(|s| RUNNERS.contains(&stem(s).as_str()))
    {
        return Some(RUNNER_NOTE);
    }
    // `python3.12` and friends.
    let plain = program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
    if script.is_none() && INTERPRETERS.contains(&plain) {
        return Some(NO_SCRIPT_NOTE);
    }
    if LAUNCHERS.contains(&program.as_str()) {
        return Some(LAUNCHER_NOTE);
    }
    env.any(|name| LOADERS.iter().any(|l| l.eq_ignore_ascii_case(name)))
        .then_some(LOADER_NOTE)
}

/// Names that usually hold a secret. A reminder, not a guarantee: a secret under another name
/// is not noticed. Keys and tokens are out of scope in this version.
fn looks_secret(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    [
        "KEY",
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "AUTH",
    ]
    .iter()
    .any(|w| upper.contains(w))
}

pub const NO_SECRETS: &str = "Observatory doesn’t store keys, tokens or passwords for plug-ins in this version, so a plug-in that needs one can’t be set up yet. This name looks like one. (Only a reminder: Observatory can’t recognise every secret, and what you write here is stored as plain text.)";

fn check_env(name: &str, value: &str) -> Result<(), String> {
    let plain = !name.is_empty()
        && name.len() <= 64
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !name.as_bytes()[0].is_ascii_digit();
    if !plain {
        return Err(
            "An environment name uses letters, digits and _, and doesn’t start with a digit."
                .to_owned(),
        );
    }
    let upper = name.to_ascii_uppercase();
    if looks_secret(&upper) {
        return Err(NO_SECRETS.to_owned());
    }
    if upper.starts_with("OBSERVATORY_")
        || upper.ends_with("_PROXY")
        || matches!(upper.as_str(), "SYSTEMROOT" | "WINDIR" | "TEMP" | "TMP")
    {
        return Err(format!(
            "{name} is set by Observatory (or never passed on), so it can’t be set here."
        ));
    }
    if value
        .chars()
        .any(|c| c.is_control() || crate::dev::commands::is_format(c))
    {
        return Err(format!(
            "The value of {name} has characters that can’t be shown."
        ));
    }
    Ok(())
}

/// Everything about an entry that can be judged without the disk.
pub fn check(s: &Server) -> Result<(), String> {
    let name = s.name.trim();
    if name.is_empty() {
        return Err("Give the plug-in a name.".to_owned());
    }
    if name.chars().count() > MAX_NAME || clean_text(name) != name {
        return Err(format!(
            "The name can be up to {MAX_NAME} ordinary characters."
        ));
    }
    super::launch::check_path_text(&s.program.path, "program")?;
    if let Some(script) = &s.script {
        super::launch::check_path_text(&script.path, "script")?;
    }
    // Counted as the confirmation shows them, escapes included, so it can show all of it.
    let lines = shown_lines(
        &s.program.path,
        s.script.as_ref().map(|s| s.path.as_str()),
        &s.args,
        &s.env,
    );
    if lines > MAX_SHOWN_LINES {
        return Err(format!(
            "The paths, arguments and environment are too long for the confirmation window, which has to show all of them: they need {lines} lines and {MAX_SHOWN_LINES} fit. An accented letter or a symbol takes up to nine places there. Shorten them, or put them in a file the plug-in reads."
        ));
    }
    if !crate::dev::commands::valid_args(&s.args) {
        return Err("The arguments have characters that can’t be shown.".to_owned());
    }
    if s.args
        .iter()
        .any(|a| a.starts_with('-') && looks_secret(a.split('=').next().unwrap_or_default()))
    {
        return Err(NO_SECRETS.to_owned());
    }
    if s.env.len() > MAX_ENV {
        return Err(format!("Up to {MAX_ENV} environment entries."));
    }
    s.env.iter().try_for_each(|(k, v)| check_env(k, v))
}

/// An id made from the name, not used yet.
pub fn new_id(name: &str, taken: &[Server]) -> String {
    let mut base = String::new();
    for c in name.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            base.push(c);
        } else if !base.is_empty() && !base.ends_with('-') {
            base.push('-');
        }
        if base.len() >= 14 {
            break;
        }
    }
    let base = base.trim_matches('-');
    let base = if base.is_empty() { "plugin" } else { base };
    (1..)
        .map(|n| {
            if n == 1 {
                base.to_owned()
            } else {
                format!("{base}-{n}")
            }
        })
        .find(|id| taken.iter().all(|s| s.id != *id))
        .unwrap_or_default()
}

/// The plug-ins in `settings`, checked, their seals included. Two entries with one id: only the first counts.
pub fn servers(settings: &Settings, key: &SealKey) -> Vec<Server> {
    let mut out: Vec<Server> = Vec::new();
    for v in settings
        .get(KEY)
        .and_then(JsonValue::as_array)
        .into_iter()
        .flatten()
    {
        if out.len() == MAX_SERVERS {
            break;
        }
        if let Some(s) = Server::from_json(&v.to_serde_json(), key)
            && out.iter().all(|o| o.id != s.id)
        {
            out.push(s);
        }
    }
    out
}

pub fn find(settings: &Settings, key: &SealKey, id: &str) -> Option<Server> {
    servers(settings, key).into_iter().find(|s| s.id == id)
}

/// Stores `servers` with their seals. They must come from [`servers`] (which takes away what no
/// valid seal covers) or from a confirmation: this seals what it is given.
pub fn store(settings: &mut Settings, key: &SealKey, servers: &[Server]) {
    let entries = servers
        .iter()
        .map(|s| {
            let mut entry = s.to_json();
            if s.claims() {
                entry["seal"] = json!(key.seal(&s.confirmed()));
            }
            entry
        })
        .collect();
    settings.set(KEY, JsonValue::from(Value::Array(entries)));
}

/// Changes one plug-in in place. `false` when it is not there any more.
pub fn change(
    settings: &mut Settings,
    key: &SealKey,
    id: &str,
    f: impl FnOnce(&mut Server),
) -> bool {
    let mut all = servers(settings, key);
    let Some(s) = all.iter_mut().find(|s| s.id == id) else {
        return false;
    };
    f(s);
    store(settings, key, &all);
    true
}

/// A restore never brings plug-ins with it: whatever the backup holds, this PC keeps the list
/// it had (a backup must not add, change or enable a program).
pub fn carry(restored: &mut Settings, before: &Settings) {
    match before.get(KEY) {
        Some(mine) => restored.set(KEY, mine.clone()),
        None => {
            if restored.get(KEY).is_some() {
                restored.set(KEY, JsonValue::Array(Vec::new()));
            }
        }
    }
}

/// The tool's name as the model sees it: `mcp__<plug-in>__<tool>`, letters, digits, `_` and
/// `-`, at most 64 characters. A name that had to be changed to fit ends in a piece of its
/// hash. Two tools can still be named so that they share one: such a plug-in is refused
/// ([`super::manager::read_tools`]), and [`super::offer::tools`] offers neither.
pub fn wire_name(server: &str, tool: &str) -> String {
    use sha2::{Digest, Sha256};
    let plain: String = tool
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let full = format!("{PREFIX}{server}__{plain}");
    if plain == tool && full.len() <= MAX_TOOL_NAME {
        return full;
    }
    let hash: String = Sha256::digest(tool.as_bytes())
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect();
    let cut: String = full.chars().take(MAX_TOOL_NAME - hash.len() - 1).collect();
    format!("{cut}_{hash}")
}

pub const PREFIX: &str = "mcp__";

/// A path's last part, for messages.
pub fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned())
}
