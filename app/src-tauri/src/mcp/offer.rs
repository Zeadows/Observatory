//! Which plug-in tools a reply is offered, and how the model sees them. Chosen once, before
//! the first request; the list stays the same for the whole reply.

use super::config::{self, Kind, Server, ToolSetting};
use super::manager::Listed;
use serde_json::{Value, json};

/// The most plug-in tools in one reply. A small model picks badly from a long list, and every
/// definition costs context in every request.
pub const MAX_OFFERED: usize = 32;
/// The longest description the model gets, in characters.
const MAX_DESCRIPTION: usize = 1024;
/// The largest definition offered, as JSON text. A bigger tool can't be switched on.
pub const MAX_DEFINITION: usize = 8 * 1024;

/// One tool offered in a reply, pinned to the definition you switched on.
#[derive(Clone, Debug, PartialEq)]
pub struct Offered {
    pub server: String,
    pub server_name: String,
    pub program: String,
    pub unverified: bool,
    pub tool: String,
    /// The name the model uses.
    pub wire: String,
    pub fingerprint: String,
    pub kind: Kind,
    /// The definition as sent.
    pub definition: Value,
}

impl Offered {
    /// What "What was sent" and the reply's step say about where a call went.
    pub fn to_json(&self) -> Value {
        json!({
            "serverId": self.server,
            "server": self.server_name,
            "program": self.program,
            "unverified": self.unverified,
            "tool": self.tool,
            "kind": self.kind.id(),
        })
    }
}

/// A tool as the model gets it: its name with the plug-in's id in front, the start of its
/// description as plain text, and its input schema.
pub fn definition(server: &str, name: &str, description: &str, schema: &Value) -> Value {
    let mut text = config::clean_text(description);
    if text.chars().count() > MAX_DESCRIPTION {
        text = text.chars().take(MAX_DESCRIPTION - 1).collect::<String>() + "…";
    }
    let mut parameters = schema.clone();
    if let Some(o) = parameters.as_object_mut() {
        o.remove("$schema");
        o.insert("type".to_owned(), json!("object"));
        o.entry("properties").or_insert_with(|| json!({}));
    }
    json!({"type": "function", "function": {
        "name": config::wire_name(server, name),
        "description": text,
        "parameters": parameters,
    }})
}

/// Whether Plan mode leaves a tool of this kind out.
fn plan_allows(kind: Kind) -> bool {
    matches!(kind, Kind::Read | Kind::Network)
}

/// Whether a reply could offer anything of this plug-in at all.
pub fn has_tools(server: &Server, plan: bool) -> bool {
    server.enabled
        && server.tools.values().any(|t| {
            t.effective_setting() != ToolSetting::Off
                && t.chars <= MAX_DEFINITION
                && (!plan || plan_allows(t.effective_kind()))
        })
}

/// The tools of a running plug-in that are switched on and still the ones you looked at.
pub fn tools(server: &Server, listed: &[Listed], plan: bool) -> Vec<Offered> {
    if !server.enabled {
        return Vec::new();
    }
    let wire = |l: &Listed| config::wire_name(&server.id, &l.name);
    listed
        .iter()
        // Two tools with one name for the model: unclear which one it means, so neither.
        .filter(|l| listed.iter().filter(|o| wire(o) == wire(l)).count() == 1)
        .filter_map(|l| {
            let tool = server.tools.get(&l.name)?;
            let on = tool.effective_setting() != ToolSetting::Off
                && tool.fingerprint == l.fingerprint
                && l.chars <= MAX_DEFINITION
                && (!plan || plan_allows(tool.effective_kind()));
            on.then(|| Offered {
                server: server.id.clone(),
                server_name: server.name.clone(),
                program: server.program.path.clone(),
                unverified: server.unverified().is_some(),
                tool: l.name.clone(),
                wire: wire(l),
                fingerprint: l.fingerprint.clone(),
                kind: tool.effective_kind(),
                definition: definition(&server.id, &l.name, &l.description, &l.schema),
            })
        })
        .collect()
}
