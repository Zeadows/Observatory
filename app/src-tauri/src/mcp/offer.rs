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
/// The deepest input schema offered. A chat file holds what was sent, and can only be read back
/// down to 128 levels.
pub const MAX_DEPTH: usize = 32;
/// Why a tool can't be switched on.
pub const CANNOT_SEND: &str = "This tool’s definition is over 8 KB or nested more than 32 levels deep, so it can’t be sent to a model or switched on.";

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

/// Whether a schema, or a call's arguments, are nested deeper than [`MAX_DEPTH`].
pub fn too_deep(value: &Value) -> bool {
    fn within(v: &Value, left: usize) -> bool {
        match v {
            Value::Array(a) => left > 0 && a.iter().all(|v| within(v, left - 1)),
            Value::Object(o) => left > 0 && o.values().all(|v| within(v, left - 1)),
            _ => true,
        }
    }
    !within(value, MAX_DEPTH)
}

/// The words in a schema as plain text, like the description. Everything the plug-in needs
/// back as it wrote it (property names, allowed values) stays; the setup page shows hidden
/// characters in those.
fn clean_words(schema: &mut Value) {
    match schema {
        Value::Array(a) => a.iter_mut().for_each(clean_words),
        Value::Object(o) => {
            for (key, v) in o.iter_mut() {
                match v {
                    Value::String(text)
                        if matches!(key.as_str(), "description" | "title" | "$comment") =>
                    {
                        *text = config::clean_text(text);
                    }
                    v => clean_words(v),
                }
            }
        }
        _ => {}
    }
}

/// A tool as the model gets it: its name with the plug-in's id in front, the start of its
/// description as plain text (marked where it was cut), and its input schema. Also how long
/// the description was, when it was cut.
pub fn definition(
    server: &str,
    name: &str,
    description: &str,
    schema: &Value,
) -> (Value, Option<usize>) {
    let mut text = config::clean_text(description);
    let cut = config::cut_text(&mut text, MAX_DESCRIPTION);
    let mut parameters = schema.clone();
    clean_words(&mut parameters);
    if let Some(o) = parameters.as_object_mut() {
        o.remove("$schema");
        o.insert("type".to_owned(), json!("object"));
        o.entry("properties").or_insert_with(|| json!({}));
    }
    let definition = json!({"type": "function", "function": {
        "name": config::wire_name(server, name),
        "description": text,
        "parameters": parameters,
    }});
    (definition, cut)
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
                && !l.definition.is_null()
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
                definition: l.definition.clone(),
            })
        })
        .collect()
}
