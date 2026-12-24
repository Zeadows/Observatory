//! The permission engine's vocabulary: capabilities, scopes, decisions, profiles and which tool
//! needs what. Nothing here reads the disk or the settings; [`super::engine`] does.

use crate::dev::policy::is_within;
use std::path::Path;

/// What a tool call does. Each is granted separately (D17: read, write and execute are
/// separate permissions), always with a scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Capability {
    /// Read files inside a workspace folder (today's four lookups).
    Read,
    /// Create or change files inside a workspace folder (H2: the write tools, each decided by
    /// the edit approval, see [`EditApproval`]).
    Write,
    /// Run a program with the current user's permissions and a checked starting folder.
    Execute,
    /// Reach a host on the network (web access, D18). Not built yet.
    Network,
}

pub const ALL_CAPABILITIES: [Capability; 4] = [
    Capability::Read,
    Capability::Write,
    Capability::Execute,
    Capability::Network,
];

impl Capability {
    pub fn id(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Execute => "execute",
            Self::Network => "network",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        ALL_CAPABILITIES.into_iter().find(|c| c.id() == id)
    }

    /// Plain words for the page and the confirmation dialog.
    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "read files (read-only)",
            Self::Write => "change files",
            Self::Execute => "run programs",
            Self::Network => "use the web",
        }
    }

    /// Whether Observatory has anything behind this capability yet. A profile that needs an
    /// unavailable capability can't be chosen.
    pub fn available(self) -> Result<(), &'static str> {
        match self {
            Self::Read | Self::Write | Self::Execute => Ok(()),
            Self::Network => Err("Web access isn't built yet: Observatory has no web backend."),
        }
    }
}

/// Where a capability applies: a workspace folder (files), a host (network) or a plug-in.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    /// A folder, as its full path. Covers everything inside it.
    Folder(String),
    /// A host name, lower case. Covers only itself.
    Host(String),
    /// A plug-in, by its id (D20). Covers only itself.
    Server(String),
}

impl Scope {
    pub fn folder(path: impl Into<String>) -> Self {
        Self::Folder(path.into())
    }

    pub fn host(name: &str) -> Self {
        Self::Host(name.trim().to_ascii_lowercase())
    }

    /// The text shown and stored (`D:\proj` or `example.org`).
    pub fn text(&self) -> &str {
        match self {
            Self::Folder(p) | Self::Host(p) | Self::Server(p) => p,
        }
    }

    /// Whether `other` lies inside this scope: a folder inside this folder (Windows rules: no
    /// case, `\` or `/`), the same host or the same plug-in. Different kinds never cover each
    /// other.
    pub fn covers(&self, other: &Scope) -> bool {
        match (self, other) {
            (Self::Folder(a), Self::Folder(b)) => is_within(Path::new(b), Path::new(a)),
            (Self::Host(a), Self::Host(b)) => a.eq_ignore_ascii_case(b),
            (Self::Server(a), Self::Server(b)) => a == b,
            _ => false,
        }
    }
}

/// The answer for one tool call. Rules combine strictest first: deny > ask > allow. `Ord`
/// follows strictness, so the stricter of two decisions is their `max`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

impl Decision {
    pub fn id(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Ask => "ask",
            Self::Deny => "deny",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        [Self::Allow, Self::Ask, Self::Deny]
            .into_iter()
            .find(|d| d.id() == id)
    }
}

/// The four built-in profiles (D17).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProfileId {
    ChatOnly,
    ChatWeb,
    Coding,
    CodingWeb,
}

pub const ALL_PROFILES: [ProfileId; 4] = [
    ProfileId::ChatOnly,
    ProfileId::ChatWeb,
    ProfileId::Coding,
    ProfileId::CodingWeb,
];

impl ProfileId {
    pub fn id(self) -> &'static str {
        match self {
            Self::ChatOnly => "chatOnly",
            Self::ChatWeb => "chatWeb",
            Self::Coding => "coding",
            Self::CodingWeb => "codingWeb",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        ALL_PROFILES.into_iter().find(|p| p.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ChatOnly => "Chat Only",
            Self::ChatWeb => "Chat + Web",
            Self::Coding => "Coding",
            Self::CodingWeb => "Coding + Web",
        }
    }

    /// One plain-English sentence for the picker.
    pub fn summary(self) -> String {
        match self {
            Self::ChatOnly => {
                "The model sees this chat, your attachments, your custom instructions and skills you turn on. No workspace tools: it can't read your files, run anything or go online."
            }
            Self::ChatWeb => {
                "Chat Only, plus web search and pages. Anything sent to the web leaves this PC."
            }
            Self::Coding => {
                return format!(
                    "The model may read files in your workspace folders, and change them as your edit approval allows (by default it asks before each change, and every change can be undone). Commands ask for your approval unless a project command rule matches. {}",
                    crate::dev::commands::sandbox::access().text()
                );
            }
            Self::CodingWeb => "Coding, plus web search and pages.",
        }
        .to_owned()
    }

    /// What the profile grants. H2: Coding grants Write too; each change is then decided by the
    /// edit approval. H3: Coding also grants Execute, which has its own command approval.
    pub fn grants(self) -> &'static [Capability] {
        match self {
            Self::ChatOnly => &[],
            Self::ChatWeb => &[Capability::Network],
            Self::Coding => &[Capability::Read, Capability::Write, Capability::Execute],
            Self::CodingWeb => &[Capability::Read, Capability::Write, Capability::Network],
        }
    }

    pub fn grants_capability(self, c: Capability) -> bool {
        self.grants().contains(&c)
    }

    /// Whether the profile can be chosen: every capability it grants must exist.
    pub fn available(self) -> Result<(), &'static str> {
        self.grants().iter().try_for_each(|c| c.available())
    }

    /// Whether moving from `self` to `to` grants anything `self` did not (a raise, which needs
    /// the owner's native confirmation). Moving to a profile that grants a subset is a lowering.
    pub fn is_raise_to(self, to: ProfileId) -> bool {
        to.grants().iter().any(|c| !self.grants_capability(*c))
    }
}

/// How a tool name is judged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolClass {
    /// `load_skill`: returns the text of a turned-on skill; never touches a file, a program or
    /// the network, so it is allowed in every profile (review 03 R4) whenever it was offered.
    Skill,
    /// A tool that needs a capability.
    Needs(Capability),
    /// H7: `remember`: proposes a note for the project's memory. Always asked about.
    Remember,
    /// D20: a plug-in's tool. What it does is what you said it does ([`crate::mcp::config::Kind`]),
    /// and it is decided apart from the workspace tools.
    Mcp,
}

/// The class of a tool by name; `None` for every name Observatory does not have (denied).
pub fn classify(tool: &str) -> Option<ToolClass> {
    if tool == crate::chat::tool_permissions::SKILL_TOOL {
        return Some(ToolClass::Skill);
    }
    if tool == crate::chat::tool_permissions::REMEMBER_TOOL {
        return Some(ToolClass::Remember);
    }
    if tool.starts_with(crate::mcp::config::PREFIX) {
        return Some(ToolClass::Mcp);
    }
    if crate::dev::tools::TOOL_NAMES.contains(&tool) {
        return Some(ToolClass::Needs(Capability::Read));
    }
    if crate::dev::edits::is_write_tool(tool) {
        return Some(ToolClass::Needs(Capability::Write));
    }
    if tool == crate::dev::commands::NAME {
        return Some(ToolClass::Needs(Capability::Execute));
    }
    None
}

/// H2: how changes to files are approved, in chats whose profile grants Write. Stored as
/// Observatory's own `editApproval` key; checked in Rust ([`EditApproval::parse`]), default
/// [`EditApproval::AskEach`]. Moving, deleting and replacing a whole existing file are asked
/// about whatever this says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EditApproval {
    /// Every change waits for the owner, who sees its diff first (the default).
    #[default]
    AskEach,
    /// The first change of a reply (task) waits; allowing it for the reply lets the rest of
    /// that reply's changes in the same folder go ahead, each shown with its diff and undo.
    OncePerTask,
    /// Changes in the workspace folders go ahead without asking, each shown with its diff and
    /// an undo.
    AllowInFolder,
}

/// The settings key.
pub const EDIT_APPROVAL_KEY: &str = "editApproval";

pub const ALL_EDIT_APPROVALS: [EditApproval; 3] = [
    EditApproval::AskEach,
    EditApproval::OncePerTask,
    EditApproval::AllowInFolder,
];

impl EditApproval {
    pub fn id(self) -> &'static str {
        match self {
            Self::AskEach => "askEach",
            Self::OncePerTask => "oncePerTask",
            Self::AllowInFolder => "allowInFolder",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        ALL_EDIT_APPROVALS.into_iter().find(|a| a.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AskEach => "Ask before each edit",
            Self::OncePerTask => "Ask once per task",
            Self::AllowInFolder => "Allow in the workspace folders",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Self::AskEach => {
                "Every change waits for you: you see what will change, then Allow or Deny."
            }
            Self::OncePerTask => {
                "The first change of each reply waits for you; if you allow changes for that reply, the rest go ahead and are shown afterwards with an undo."
            }
            Self::AllowInFolder => {
                "Changes inside your workspace folders go ahead without asking; each one is shown afterwards with an undo."
            }
        }
    }

    /// The setting as stored (missing or unknown = the default, the strictest).
    pub fn from_settings(settings: &observatory_chats::Settings) -> Self {
        settings
            .get(EDIT_APPROVAL_KEY)
            .and_then(observatory_chats::JsonValue::as_str)
            .and_then(Self::parse)
            .unwrap_or(Self::AskEach)
    }

    /// Whether moving from `self` to `to` asks less (a raise, confirmed natively).
    pub fn is_raise_to(self, to: Self) -> bool {
        to > self
    }
}
