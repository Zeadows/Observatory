//! Tool permissions, ported from LOCAL's `server/permissions/tools.js`. Nothing is allowed
//! unless listed here.
//! - chat: no tools at all (no files, shell, web or anything else).
//! - developer: four read-only lookups inside the folders the owner allowed
//!   (`list_folder`, `read_file`, `search_text`, `find_files`; see `dev/tools.rs`).
//! - `load_skill` is not a file tool: it returns the text of one turned-on skill by name, and is
//!   allowed in either mode only when the reply was built with skills on. A skill can never add
//!   a tool to this list.
//!
//! [`assert_request_allowed`] is the last check before any request goes to Ollama.

use serde_json::Value;

pub const SKILL_TOOL: &str = "load_skill";
const DEVELOPER_TOOLS: [&str; 4] = ["list_folder", "read_file", "search_text", "find_files"];

/// The tools a request may use. `skills` adds `load_skill` and nothing else.
pub fn allowed_tools(mode: &str, skills: bool) -> Result<Vec<&'static str>, String> {
    let mut list: Vec<&'static str> = match mode {
        "chat" => Vec::new(),
        "developer" => DEVELOPER_TOOLS.to_vec(),
        other => return Err(format!("Unknown mode: {other}")),
    };
    if skills {
        list.push(SKILL_TOOL);
    }
    Ok(list)
}

fn name_of(v: &Value) -> &str {
    v.get("function")
        .and_then(|f| f.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("?")
}

/// Throws (returns the reason) if anything not allowed slipped into the request.
pub fn assert_request_allowed(mode: &str, request: &Value, skills: bool) -> Result<(), String> {
    let allowed = allowed_tools(mode, skills)?;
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
