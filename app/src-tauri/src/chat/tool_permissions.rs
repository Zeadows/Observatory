//! Tool permissions, ported from LOCAL's `server/permissions/tools.js`. Nothing is allowed
//! unless listed here.
//! - chat: no tools at all (no files, shell, web or anything else).
//! - developer: four read-only lookups inside the folders the owner allowed
//!   (`list_folder`, `read_file`, `search_text`, `find_files`; see `dev/tools.rs`), and (H2)
//!   the write tools (`write_file`, `edit_file`, `create_folder`, `move`, `delete`; see
//!   `dev/edits.rs`), offered only when the chat's profile grants Write. Listed here does not
//!   mean allowed: the permission engine decides every call when it would run.
//! - `load_skill` is not a file tool: it returns the text of one turned-on skill by name, and is
//!   allowed in either mode only when the reply was built with skills on. A skill can never add
//!   a tool to this list.
//! - H7: `remember` proposes a note for the project's memory. It saves nothing by itself, and is
//!   offered only when project memory and proposals are both on.
//! - D20: a plug-in's tools are offered only in a chat where you switched the plug-in on, and
//!   only the ones chosen when the reply started.
//!
//! [`assert_tools_allowed`] checks the offered tools and conversation before a request goes to Ollama.

use serde_json::Value;

pub const SKILL_TOOL: &str = "load_skill";
pub const REMEMBER_TOOL: &str = "remember";
const READ_TOOLS: [&str; 4] = ["list_folder", "read_file", "search_text", "find_files"];
const WRITE_TOOLS: [&str; 5] = ["write_file", "edit_file", "create_folder", "move", "delete"];

/// The tools a request may use. `skills` adds `load_skill` and nothing else; `edits` (H2: the
/// chat's profile grants Write) adds the write tools in Developer mode only.
#[cfg(test)]
pub fn allowed_tools(mode: &str, skills: bool, edits: bool) -> Result<Vec<&'static str>, String> {
    let (reads, edits, commands) = match mode {
        "chat" => (false, false, false),
        "developer" => (true, edits, edits),
        "plan" => (true, false, true),
        other => return Err(format!("Unknown mode: {other}")),
    };
    Ok(workspace_tools(reads, edits, commands, skills))
}

fn name_of(v: &Value) -> &str {
    v.get("function")
        .and_then(|f| f.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("?")
}

/// Throws (returns the reason) if anything not allowed slipped into the request.
#[cfg(test)]
pub fn assert_request_allowed(
    mode: &str,
    request: &Value,
    skills: bool,
    edits: bool,
) -> Result<(), String> {
    let allowed = allowed_tools(mode, skills, edits)?;
    assert_tools_allowed(mode, request, &allowed)
}

pub(super) fn workspace_tools(
    reads: bool,
    edits: bool,
    commands: bool,
    skills: bool,
) -> Vec<&'static str> {
    let mut tools = Vec::new();
    if reads {
        tools.extend(READ_TOOLS);
    }
    if edits {
        tools.extend(WRITE_TOOLS);
    }
    if commands {
        tools.push(crate::dev::commands::NAME);
    }
    if skills {
        tools.push(SKILL_TOOL);
    }
    tools
}

pub(super) fn assert_tools_allowed(
    mode: &str,
    request: &Value,
    allowed: &[&str],
) -> Result<(), String> {
    if let Some(tools) = request.get("tools") {
        let Some(list) = tools.as_array().filter(|l| l.len() <= allowed.len()) else {
            return Err(format!("Tools are not permitted in {mode} mode"));
        };
        for t in list {
            let name = name_of(t);
            if t.get("type").and_then(Value::as_str) != Some("function") || !allowed.contains(&name)
            {
                return Err(format!("Tool {name} is not permitted in {mode} mode"));
            }
        }
    }
    let messages = request.get("messages").and_then(Value::as_array);
    for m in messages.into_iter().flatten() {
        if m.get("role").and_then(Value::as_str) == Some("tool") {
            let name = m.get("tool_name").and_then(Value::as_str).unwrap_or("");
            if allowed.is_empty() || !allowed.contains(&name) {
                return Err(format!("Tool messages are not permitted in {mode} mode"));
            }
        }
        if let Some(calls) = m.get("tool_calls") {
            if allowed.is_empty() {
                return Err(format!("Tool messages are not permitted in {mode} mode"));
            }
            for c in calls.as_array().into_iter().flatten() {
                let name = name_of(c);
                if !allowed.contains(&name) {
                    return Err(format!("Tool {name} is not permitted in {mode} mode"));
                }
            }
        }
    }
    Ok(())
}
