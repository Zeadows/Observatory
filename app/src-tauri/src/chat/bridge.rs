//! The Chat page's Tauri commands: thin wrappers over [`ChatService`].
//!
//! Every command runs off the main thread (they touch the disk or Ollama). Errors reach the
//! page as a rejected promise carrying a plain-English string. Turn events go to the page
//! through the `onEvent` channel passed to `chat_send`, `chat_edit` and `chat_regenerate`.
//! The contract is `docs/architecture/2026-12-09-phase2c-chat-contract.md`.

use crate::applog::{self, Logger};
use crate::bridge_util::off_main;
use crate::chat::service::{ChatService, ModelsReply, Sink, SummaryDto};
use crate::paths::AppPaths;
use observatory_chats::SettingsStore;
use observatory_ollama::{OllamaClient, StreamConfig};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tauri::State;
use tauri::ipc::Channel;

/// Managed state: the one chat service of the app.
pub struct ChatState(Arc<ChatService>);

impl ChatState {
    /// Opens (creating if needed) the chats folder in `paths` and talks to Ollama through
    /// `client` (the app passes the one for 127.0.0.1:11434). Replies follow `settings` (shared
    /// with the Settings page); turns are logged to `log`.
    pub fn open(
        paths: &AppPaths,
        settings: Arc<SettingsStore>,
        client: OllamaClient,
        log: Arc<Logger>,
        picker: Arc<dyn crate::data::picker::FolderPicker>,
        chosen: Arc<crate::data::picker::ChosenFolders>,
        confirmer: Arc<dyn crate::permissions::confirm::Confirmer>,
    ) -> Result<Self, String> {
        let service = ChatService::open(paths, settings, client, StreamConfig::default())?
            .with_logger(log)
            .with_picker(picker, chosen)
            .with_events(crate::events::global())
            .with_confirmer(confirmer);
        // LOCAL's start-up clean-up: attached a day ago and never sent. Not fatal.
        let _ = service.uploads().clean_unsent();
        // S1a: what a crash or a cut-off save left behind. Not fatal either.
        startup_cleanup(paths, &service);
        // S3: finish or undo trash moves a crash cut short, and remove chats kept 30 days.
        let (recovered, purged) = service.trash().recover_and_purge(service.uploads());
        if recovered + purged > 0 {
            applog::event(
                applog::Level::Info,
                "trash",
                "startup tidy",
                &[
                    ("moves_undone", recovered.into()),
                    ("expired_removed", purged.into()),
                ],
            );
        }
        // The skills folder starts with LOCAL's starter skills (only when it does not exist).
        if let Err(e) = crate::skills::store::seed_starters(&paths.skills) {
            applog::event(
                applog::Level::Warn,
                "skills",
                "starter skills not created",
                &[("error", applog::text(e))],
            );
        }
        Ok(Self(Arc::new(service)))
    }

    /// The service, for the upload commands (they share its upload store).
    pub(crate) fn service(&self) -> Arc<ChatService> {
        Arc::clone(&self.0)
    }
}

/// Temporary files and orphaned upload files younger than this are left alone at start-up:
/// a save that is running right now (another store instance) is never disturbed.
const STALE_AFTER: Duration = Duration::from_secs(60);

/// Removes temporary files that interrupted saves left in the data folder (settings), the
/// chats, uploads, exports, knowledge, workflows, memory and skills folders (skills: two levels down, never through a
/// link), and moves upload data files that never got their
/// description into `uploads/orphans/` (review 02 D7, D12). Each step is logged by count.
pub(crate) fn startup_cleanup(paths: &AppPaths, service: &ChatService) -> Vec<String> {
    let mut notes = Vec::new();
    for dir in [
        paths.data.clone(),
        paths.chats.clone(),
        service.uploads().dir().to_path_buf(),
        paths.exports.clone(),
    ] {
        let removed = observatory_chats::sweep_temp_files(&dir, STALE_AFTER);
        if !removed.is_empty() {
            notes.push(format!(
                "start-up: removed {} temporary file(s) left by an interrupted save in {}",
                removed.len(),
                dir.file_name()
                    .map_or_else(|| "the data folder".into(), |n| n.to_string_lossy())
            ));
        }
    }
    // S8b: an Ollama installer left by an install that never finished (crash, power cut).
    let installer = crate::local_ai::install::sweep_leftovers(&paths.downloads);
    if installer > 0 {
        notes.push(format!(
            "start-up: removed {installer} file(s) left by an unfinished Ollama install in downloads"
        ));
    }
    // Skills save `CORE.md` at the top and `<group>/<skill>/SKILL.md` below it, through the
    // same atomic write; the same rule applies in each of those folders.
    let skills: usize = skill_folders(&paths.skills)
        .iter()
        .map(|dir| observatory_chats::sweep_temp_files(dir, STALE_AFTER).len())
        .sum();
    if skills > 0 {
        notes.push(format!(
            "start-up: removed {skills} temporary file(s) left by an interrupted save in skills"
        ));
    }
    let knowledge = service.knowledge().store().sweep_temp_files(STALE_AFTER);
    if knowledge > 0 {
        notes.push(format!(
            "start-up: removed {knowledge} temporary file(s) left by an interrupted save in knowledge"
        ));
    }
    let workflows = crate::workflows::store::WorkflowStore::new(
        paths.workflows.clone(),
        paths.workflow_reviews.clone(),
    )
    .sweep_temp_files(STALE_AFTER);
    if workflows > 0 {
        notes.push(format!(
            "start-up: removed {workflows} temporary file(s) left by an interrupted save in workflows"
        ));
    }
    let memory = service.memory().store().sweep_temp_files(STALE_AFTER);
    if memory > 0 {
        notes.push(format!(
            "start-up: removed {memory} temporary file(s) left by an interrupted save in memory"
        ));
    }
    match service.uploads().move_orphans(STALE_AFTER) {
        Ok(moved) if !moved.is_empty() => notes.push(format!(
            "start-up: moved {} attached file(s) with no description into uploads/orphans",
            moved.len()
        )),
        Ok(_) => {}
        Err(e) => notes.push(format!(
            "start-up: could not check the uploads folder ({e})"
        )),
    }
    for note in &notes {
        applog::info(note);
    }
    notes
}

/// The skills folder, its group folders and their skill folders (two levels, as the skills
/// store lays them out). Links and junctions are never followed, at any level, and a folder
/// that can't be read is skipped.
fn skill_folders(root: &Path) -> Vec<std::path::PathBuf> {
    fn real_dir(path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !crate::win_fs::is_link(&m))
    }
    fn subfolders(dir: &Path) -> Vec<std::path::PathBuf> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| real_dir(p))
            .collect()
    }
    if !real_dir(root) {
        return Vec::new();
    }
    let mut out = vec![root.to_path_buf()];
    for group in subfolders(root) {
        out.extend(subfolders(&group));
        out.push(group);
    }
    out
}

const TASK: &str = "The chat task failed";

fn sink(channel: Channel<Value>) -> Sink {
    // A closed page is not a reason to stop the reply: it is still saved.
    Box::new(move |event| {
        let _ = channel.send(event);
    })
}

#[tauri::command]
pub async fn chat_models(state: State<'_, ChatState>) -> Result<ModelsReply, String> {
    off_main(state.service(), "chat_models", TASK, |s| Ok(s.models())).await
}

#[tauri::command]
pub async fn chats_list(
    state: State<'_, ChatState>,
    query: Option<String>,
) -> Result<Vec<SummaryDto>, String> {
    off_main(state.service(), "chats_list", TASK, move |s| {
        s.list(query.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn chat_get(state: State<'_, ChatState>, id: String) -> Result<Value, String> {
    off_main(state.service(), "chat_get", TASK, move |s| s.get(&id)).await
}

#[tauri::command]
pub async fn chat_create(state: State<'_, ChatState>, model: String) -> Result<Value, String> {
    off_main(state.service(), "chat_create", TASK, move |s| {
        s.create(&model)
    })
    .await
}

#[tauri::command]
pub async fn chat_rename(
    state: State<'_, ChatState>,
    id: String,
    title: String,
) -> Result<SummaryDto, String> {
    off_main(state.service(), "chat_rename", TASK, move |s| {
        s.rename(&id, &title)
    })
    .await
}

/// H2: undoes one change (`step`) of a reply, or all of its changes (no `step`), newest first.
/// Refuses, with the reason, wherever a file changed since; never overwrites the owner's work.
#[tauri::command]
pub async fn chat_undo(
    state: State<'_, ChatState>,
    chat_id: String,
    message_id: String,
    step: Option<u32>,
) -> Result<Value, String> {
    off_main(state.service(), "chat_undo", TASK, move |s| {
        s.undo_changes(&chat_id, &message_id, step)
    })
    .await
}

#[tauri::command]
pub async fn chat_delete(state: State<'_, ChatState>, id: String) -> Result<bool, String> {
    off_main(state.service(), "chat_delete", TASK, move |s| s.delete(&id)).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // one argument per field the page sends
pub async fn chat_send(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
    content: String,
    model: String,
    attachments: Option<Vec<String>>,
    continued_from: Option<String>,
    approves_plan: Option<String>,
    check_only: Option<bool>,
    knowledge: Option<Vec<String>>,
    on_event: Channel<Value>,
) -> Result<Value, String> {
    off_main(state.service(), "chat_send", TASK, move |s| {
        let files = attachments.unwrap_or_default();
        s.send_message(
            chat_id.as_deref(),
            &content,
            &model,
            &files,
            crate::chat::service::SendOptions {
                continued_from: continued_from.as_deref(),
                approves_plan: approves_plan.as_deref(),
                check_only: check_only.unwrap_or(false),
                knowledge: &knowledge.unwrap_or_default(),
                quick: None,
            },
            sink(on_event),
        )
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // one argument per field the page sends
pub async fn chat_edit(
    state: State<'_, ChatState>,
    chat_id: String,
    message_id: String,
    content: String,
    model: String,
    resend_files: Option<String>,
    keep_files: Option<bool>,
    resend_address: Option<String>,
    resend_names: Option<Vec<String>>,
    on_event: Channel<Value>,
) -> Result<Value, String> {
    off_main(state.service(), "chat_edit", TASK, move |s| {
        let resend = crate::chat::service::switch::Resend {
            message_id: resend_files,
            keep: keep_files.unwrap_or(false),
            address: resend_address,
            files: resend_names,
        };
        s.edit_resending(
            &chat_id,
            &message_id,
            &content,
            &model,
            &resend,
            sink(on_event),
        )
    })
    .await
}

/// Answers a question again. `message_id` (S15) is the reply to replace, anywhere in the
/// conversation shown; without it, the last one.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // one argument per field the page sends
pub async fn chat_regenerate(
    state: State<'_, ChatState>,
    chat_id: String,
    model: String,
    message_id: Option<String>,
    resend_files: Option<String>,
    keep_files: Option<bool>,
    resend_address: Option<String>,
    resend_names: Option<Vec<String>>,
    on_event: Channel<Value>,
) -> Result<Value, String> {
    off_main(state.service(), "chat_regenerate", TASK, move |s| {
        let resend = crate::chat::service::switch::Resend {
            message_id: resend_files,
            keep: keep_files.unwrap_or(false),
            address: resend_address,
            files: resend_names,
        };
        s.try_again(
            &chat_id,
            message_id.as_deref(),
            &model,
            &resend,
            sink(on_event),
        )
    })
    .await
}

/// Review step 1: your choice for a chat's earlier messages when its model is on another
/// computer: `include` sends them, `fresh` leaves out everything up to `through`. `address`
/// is the connection the question was about; if it changed, nothing is saved. `undo` puts back
/// the choice the last one replaced; `saved` reads what is saved for the connection in use now
/// and `forget` deletes it ("Ask next time"); those two take no `through`.
#[tauri::command]
pub async fn chat_history_choice(
    state: State<'_, ChatState>,
    chat_id: String,
    model: String,
    choice: String,
    through: Option<String>,
    address: Option<String>,
) -> Result<Value, String> {
    off_main(state.service(), "chat_history_choice", TASK, move |s| {
        let through = through.unwrap_or_default();
        s.choose_history_for(&chat_id, &model, &choice, &through, address.as_deref())
    })
    .await
}

/// S6a: shows another version of a message; answers as `chat_get` does.
#[tauri::command]
pub async fn chat_version_switch(
    state: State<'_, ChatState>,
    chat_id: String,
    message_id: String,
) -> Result<Value, String> {
    off_main(state.service(), "chat_version_switch", TASK, move |s| {
        s.switch_version(&chat_id, &message_id)
    })
    .await
}

/// S15: the chat's branch tree; with `full`, each row's messages too (the Markdown export).
#[tauri::command]
pub async fn chat_branches(
    state: State<'_, ChatState>,
    chat_id: String,
    full: Option<bool>,
) -> Result<Value, String> {
    off_main(state.service(), "chat_branches", TASK, move |s| {
        s.branches(&chat_id, full.unwrap_or(false))
    })
    .await
}

/// S15: shows the branch a message is in; answers as `chat_version_switch` does.
#[tauri::command]
pub async fn chat_branch_show(
    state: State<'_, ChatState>,
    chat_id: String,
    message_id: String,
) -> Result<Value, String> {
    off_main(state.service(), "chat_branch_show", TASK, move |s| {
        s.show_branch(&chat_id, &message_id)
    })
    .await
}

/// S15: files on disk that a branch not shown changed. Changes nothing.
#[tauri::command]
pub async fn chat_branch_files(
    state: State<'_, ChatState>,
    chat_id: String,
) -> Result<Value, String> {
    off_main(state.service(), "chat_branch_files", TASK, move |s| {
        s.branch_files(&chat_id)
    })
    .await
}

/// S15: one saved reply with its Undo records, for the replay timeline. Changes nothing.
#[tauri::command]
pub async fn chat_replay(
    state: State<'_, ChatState>,
    chat_id: String,
    message_id: String,
) -> Result<Value, String> {
    off_main(state.service(), "chat_replay", TASK, move |s| {
        s.replay(&chat_id, &message_id)
    })
    .await
}

#[tauri::command]
pub async fn chat_stop(state: State<'_, ChatState>, chat_id: String) -> Result<bool, String> {
    off_main(state.service(), "chat_stop", TASK, move |s| {
        Ok(s.stop(&chat_id))
    })
    .await
}

// ---- Observatory's own: pin, export, delete all, request bodies, ask before each lookup ----

#[tauri::command]
pub async fn chat_pin(
    state: State<'_, ChatState>,
    id: String,
    pinned: bool,
) -> Result<SummaryDto, String> {
    off_main(state.service(), "chat_pin", TASK, move |s| {
        s.pin(&id, pinned)
    })
    .await
}

/// S16: which knowledge collections this chat may search (an empty list turns it off).
#[tauri::command]
pub async fn chat_knowledge_set(
    state: State<'_, ChatState>,
    chat_id: String,
    collections: Vec<String>,
) -> Result<Vec<String>, String> {
    off_main(state.service(), "chat_knowledge_set", TASK, move |s| {
        s.knowledge_set(&chat_id, &collections)
    })
    .await
}

/// S16: how each passage an answer used compares with its file and collection now.
#[tauri::command]
pub async fn chat_knowledge_used(
    state: State<'_, ChatState>,
    chat_id: String,
    message_id: String,
) -> Result<Vec<&'static str>, String> {
    off_main(state.service(), "chat_knowledge_used", TASK, move |s| {
        s.knowledge_used(&chat_id, &message_id)
    })
    .await
}

#[tauri::command]
pub async fn chat_export(
    state: State<'_, ChatState>,
    id: String,
    format: String,
    text: Option<String>,
    choose: Option<bool>,
) -> Result<Value, String> {
    off_main(state.service(), "chat_export", TASK, move |s| {
        s.export_to(&id, &format, text.as_deref(), choose.unwrap_or(false))
    })
    .await
}

#[tauri::command]
pub async fn chats_delete_all(
    state: State<'_, ChatState>,
    confirm: String,
) -> Result<Value, String> {
    off_main(state.service(), "chats_delete_all", TASK, move |s| {
        s.delete_all(&confirm)
    })
    .await
}

#[tauri::command]
pub async fn chat_request_body(
    state: State<'_, ChatState>,
    chat_id: String,
    message_id: String,
) -> Result<Value, String> {
    off_main(state.service(), "chat_request_body", TASK, move |s| {
        s.request_body(&chat_id, &message_id)
    })
    .await
}

/// S1a: chat files the list had to leave out, with the reason (Settings › Data).
#[tauri::command]
pub async fn chats_damaged(state: State<'_, ChatState>) -> Result<Value, String> {
    off_main(state.service(), "chats_damaged", TASK, |s| s.damaged()).await
}

/// S1a: moves one damaged chat file into `chats/damaged/` (never deletes it). The page asks
/// for confirmation first.
#[tauri::command]
pub async fn chat_move_aside(state: State<'_, ChatState>, file: String) -> Result<Value, String> {
    off_main(state.service(), "chat_move_aside", TASK, move |s| {
        s.move_aside(&file)
    })
    .await
}

/// S5: the context meter's pre-send estimate for the next message (reads model details only).
#[tauri::command]
pub async fn chat_estimate(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
    model: String,
    draft: Option<String>,
    attachments: Option<Vec<String>>,
    knowledge: Option<Vec<String>>,
) -> Result<Value, String> {
    off_main(state.service(), "chat_estimate", TASK, move |s| {
        s.estimate_for(
            chat_id.as_deref(),
            &model,
            draft.as_deref().unwrap_or_default(),
            &attachments.unwrap_or_default(),
            &knowledge.unwrap_or_default(),
        )
    })
    .await
}

/// S5 (D15): writes a summary of whole turns for review; nothing is saved. `chat_stop` cancels.
#[tauri::command]
pub async fn chat_summarise(
    state: State<'_, ChatState>,
    chat_id: String,
    first_id: String,
    last_id: String,
    model: String,
    destination: String,
) -> Result<Value, String> {
    off_main(state.service(), "chat_summarise", TASK, move |s| {
        s.summarise_to(&chat_id, &first_id, &last_id, &model, &destination)
    })
    .await
}

#[tauri::command]
pub async fn chat_compact_now(
    state: State<'_, ChatState>,
    chat_id: String,
    model: String,
) -> Result<Value, String> {
    off_main(state.service(), "chat_compact_now", TASK, move |s| {
        s.compact_now(&chat_id, &model)
    })
    .await
}

/// S5 (D15): saves a reviewed summary as derived context; the messages stay as they are.
#[tauri::command]
pub async fn chat_summary_save(
    state: State<'_, ChatState>,
    chat_id: String,
    first_id: String,
    last_id: String,
    text: String,
    model: String,
) -> Result<Value, String> {
    off_main(state.service(), "chat_summary_save", TASK, move |s| {
        s.summary_save(&chat_id, &first_id, &last_id, &text, &model)
    })
    .await
}

/// S5 (D15): removes a summary (undo); the original messages are sent again.
#[tauri::command]
pub async fn chat_summary_remove(
    state: State<'_, ChatState>,
    chat_id: String,
    summary_id: String,
) -> Result<Value, String> {
    off_main(state.service(), "chat_summary_remove", TASK, move |s| {
        s.summary_remove(&chat_id, &summary_id)
    })
    .await
}

#[tauri::command]
pub async fn chat_lookup_answer(
    state: State<'_, ChatState>,
    chat_id: String,
    lookup_id: String,
    allow: bool,
    scope: Option<String>,
) -> Result<bool, String> {
    off_main(state.service(), "chat_lookup_answer", TASK, move |s| {
        // S2b: `scope` is `once` (default), `chat` or `always` (native confirmation first).
        let answer = crate::chat::service::Answer::from_page(allow, scope.as_deref())?;
        s.answer_lookup_scoped(&chat_id, &lookup_id, answer)
    })
    .await
}
