//! Building one reply's requests: skills for the reply, the system prompt (Developer mode
//! lines, skills, the owner's instructions) and each `/api/chat` body, checked against what
//! the mode allows.

use super::turn::TurnRun;
use super::{ChatService, js_len};
use crate::chat::tool_permissions::assert_request_allowed;
use crate::dev::tools as dev_tools;
use crate::settings::service::Setup;
use crate::skills::session::{SkillSession, Where, load_skill_definition, prepare_skills};
use observatory_chats::is_valid_chat_id;
use observatory_ollama::{ChatRequestInput, HistoryMessage, build_chat_request};
use serde_json::Value;
use std::sync::Arc;

impl ChatService {
    /// Sets up skills for a reply (LOCAL's `skillsFor`): a `/name` that isn't a turned-on skill
    /// is refused here, before anything is saved.
    pub(super) fn skills_for(
        &self,
        setup: &Setup,
        slash_text: &str,
        chat_id: Option<&str>,
    ) -> Result<SkillSession, String> {
        prepare_skills(
            &self.skills,
            Some(Arc::clone(&self.audit)),
            &setup.settings,
            setup.details.tools,
            setup.context_limit,
            Some(slash_text),
            Where {
                place: "chat".to_owned(),
                chat_id: chat_id.filter(|id| is_valid_chat_id(id)).map(str::to_owned),
                model: setup.details.name.clone(),
                mode: if setup.developer { "developer" } else { "chat" }.to_owned(),
            },
        )
    }

    /// One request of a reply (LOCAL's `makeRequest`), checked against what the mode allows.
    pub(super) fn make_request(
        run: &TurnRun,
        extra: &[Value],
        dev_tools: bool,
        skill_tool: bool,
    ) -> Result<Value, String> {
        let setup = &run.setup;
        let mut tools = if dev_tools {
            dev_tools::tool_definitions()
        } else {
            Vec::new()
        };
        if skill_tool {
            tools.push(load_skill_definition(&run.skills.names()));
        }
        let request = build_chat_request(&ChatRequestInput {
            model: setup.details.name.clone(),
            history: run.history.clone(),
            system_prompt: Some(run.system_prompt.clone()),
            think: setup.think,
            supports_thinking: setup.details.thinking,
            options: setup.options.clone(),
            tools,
            extra_messages: extra.to_vec(),
        });
        let mode = if setup.developer { "developer" } else { "chat" };
        assert_request_allowed(mode, &request, run.skills.active())?;
        Ok(request)
    }
}

/// LOCAL's `charsOf` for the history sent.
pub(super) fn chars_of_history(history: &[HistoryMessage]) -> usize {
    history.iter().map(|m| js_len(&m.content)).sum()
}

/// LOCAL's `charsOf` for this reply's tool messages.
pub(super) fn chars_of_extra(extra: &[Value]) -> usize {
    extra
        .iter()
        .filter_map(|m| m.get("content").and_then(Value::as_str))
        .map(js_len)
        .sum()
}

/// What the lookups can do in Developer mode (LOCAL's `developerLines`).
pub fn developer_lines(folders: &[String], max_lookups: u64) -> String {
    let mut lines = vec![
        "You are in Developer mode. You can look at files on this PC, but only inside these folders:".to_owned(),
    ];
    lines.extend(folders.iter().map(|f| format!("- {f}")));
    lines.push("Tools (all read-only): list_folder, read_file, search_text, find_files. Use full paths from the folders above.".to_owned());
    lines.push("You cannot write, change, move or delete files, run commands or go online. Never claim you did.".to_owned());
    lines.push(format!(
        "You may make at most {max_lookups} lookups per reply, so choose them carefully. When you use a file, name its path."
    ));
    lines.join("\n")
}

/// The system prompt (LOCAL's `composeSystemPrompt`): Developer mode lines, then skills
/// (CORE.md, the list and skills loaded by `/name`), then the owner's own instructions, last,
/// so they win.
/// With skills off and chat mode it is exactly the owner's instructions.
pub fn compose_system_prompt(setup: &Setup, skill_block: &str) -> String {
    let mut parts = Vec::new();
    if setup.developer {
        parts.push(developer_lines(&setup.folders, setup.max_lookups));
    }
    if !skill_block.is_empty() {
        parts.push(skill_block.to_owned());
    }
    let own = setup.system_prompt.trim();
    if !own.is_empty() {
        parts.push(if skill_block.is_empty() {
            own.to_owned()
        } else {
            format!("## The user's own instructions (these win over any skill)\n{own}")
        });
    }
    parts.join("\n\n")
}
