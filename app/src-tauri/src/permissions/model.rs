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
    /// Create or change files inside a workspace folder. No tool does this yet.
    Write,
    /// Run a program. No tool does this yet; when one does it is never described as limited
    /// to a folder unless real OS-level isolation exists (D17).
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
            Self::Read => Ok(()),
            Self::Write => Err("No tool can change files yet."),
            Self::Execute => Err("No tool can run programs yet."),
            Self::Network => Err("Web access isn't built yet: Observatory has no web backend."),
        }
    }
}

/// Where a capability applies: a workspace folder (files) or a host (network).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    /// A folder, as its full path. Covers everything inside it.
    Folder(String),
    /// A host name, lower case. Covers only itself.
    Host(String),
}

impl Scope {
    pub fn folder(path: impl Into<String>) -> Self {
        Self::Folder(path.into())
    }

    pub fn host(name: &str) -> Self {
        Self::Host(name.trim().to_ascii_lowercase())
    }

    /// The text shown and stored (`S:\proj` or `example.org`).
    pub fn text(&self) -> &str {
        match self {
            Self::Folder(p) | Self::Host(p) => p,
        }
    }

    /// Whether `other` lies inside this scope: a folder inside this folder (Windows rules: no
    /// case, `\` or `/`), or the same host. A folder never covers a host or the reverse.
    pub fn covers(&self, other: &Scope) -> bool {
        match (self, other) {
            (Self::Folder(a), Self::Folder(b)) => is_within(Path::new(b), Path::new(a)),
            (Self::Host(a), Self::Host(b)) => a.eq_ignore_ascii_case(b),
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
    pub fn summary(self) -> &'static str {
        match self {
            Self::ChatOnly => {
                "The model sees only what you type and attach. No tools: it can't read files, run anything or go online."
            }
            Self::ChatWeb => {
                "Chat Only, plus web search and pages. Anything sent to the web leaves this PC."
            }
            Self::Coding => {
                "The model may read files in your workspace folders (read-only). It can't change files, run programs or go online."
            }
            Self::CodingWeb => "Coding, plus web search and pages.",
        }
    }

    /// What the profile grants. Write and Execute are granted by no profile yet.
    pub fn grants(self) -> &'static [Capability] {
        match self {
            Self::ChatOnly => &[],
            Self::ChatWeb => &[Capability::Network],
            Self::Coding => &[Capability::Read],
            Self::CodingWeb => &[Capability::Read, Capability::Network],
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
}

/// The class of a tool by name; `None` for every name Observatory does not have (denied).
pub fn classify(tool: &str) -> Option<ToolClass> {
    if tool == crate::chat::tool_permissions::SKILL_TOOL {
        return Some(ToolClass::Skill);
    }
    if crate::dev::tools::TOOL_NAMES.contains(&tool) {
        return Some(ToolClass::Needs(Capability::Read));
    }
    None
}
