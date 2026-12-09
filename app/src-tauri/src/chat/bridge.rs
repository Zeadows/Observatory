//! The Chat page's Tauri commands: thin wrappers over [`ChatService`].
//!
//! Every command runs off the main thread (they touch the disk or Ollama). Errors reach the
//! page as a rejected promise carrying a plain-English string. Turn events go to the page
//! through the `onEvent` channel passed to `chat_send`, `chat_edit` and `chat_regenerate`.
//! The contract is `docs/architecture/2026-12-09-phase2c-chat-contract.md`.

use crate::applog::{self, Logger};
use crate::bridge_util::off_main;
use crate::chat::service::{ChatService, ModelsReply, Sink, SummaryDto};
use observatory_chats::{ChatStore, SettingsStore};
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
    /// Opens (creating if needed) `<data_dir>/chats` and talks to Ollama through `client`
    /// (the app passes the one for 127.0.0.1:11434). Replies follow `settings` (shared with the
    /// Settings page); turns are logged to `log`.
    pub fn open(
        data_dir: &Path,
        settings: Arc<SettingsStore>,
        client: OllamaClient,
        log: Arc<Logger>,
    ) -> Result<Self, String> {
        let store = ChatStore::open(data_dir).map_err(|e| e.to_string())?;
        let service =
            ChatService::new(store, settings, client, StreamConfig::default()).with_logger(log);
        // LOCAL's start-up clean-up: attached a day ago and never sent. Not fatal.
        let _ = service.uploads().clean_unsent();
        // S1a: what a crash or a cut-off save left behind. Not fatal either.
        startup_cleanup(data_dir, &service);
        // The skills folder starts with LOCAL's starter skills (only when it does not exist).
        if let Err(e) = crate::skills::store::seed_starters(&data_dir.join("skills")) {
            applog::info(&format!(
                "skills: could not create the starter skills ({e})"
            ));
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
/// chats, uploads, exports and skills folders (skills: two levels down, never through a
/// link), and moves upload data files that never got their
/// description into `uploads/orphans/` (review 02 D7, D12). Each step is logged by count.
pub(crate) fn startup_cleanup(data_dir: &Path, service: &ChatService) -> Vec<String> {
    let mut notes = Vec::new();
    for dir in [
        data_dir.to_path_buf(),
        data_dir.join("chats"),
        service.uploads().dir().to_path_buf(),
        data_dir.join("exports"),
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
    // Skills save `CORE.md` at the top and `<group>/<skill>/SKILL.md` below it, through the
    // same atomic write; the same rule applies in each of those folders.
    let skills: usize = skill_folders(&data_dir.join("skills"))
        .iter()
        .map(|dir| observatory_chats::sweep_temp_files(dir, STALE_AFTER).len())
        .sum();
    if skills > 0 {
        notes.push(format!(
            "start-up: removed {skills} temporary file(s) left by an interrupted save in skills"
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

#[tauri::command]
pub async fn chat_delete(state: State<'_, ChatState>, id: String) -> Result<bool, String> {
    off_main(state.service(), "chat_delete", TASK, move |s| s.delete(&id)).await
}

#[tauri::command]
pub async fn chat_send(
    state: State<'_, ChatState>,
    chat_id: Option<String>,
    content: String,
    model: String,
    attachments: Option<Vec<String>>,
    on_event: Channel<Value>,
) -> Result<Value, String> {
    off_main(state.service(), "chat_send", TASK, move |s| {
        let files = attachments.unwrap_or_default();
        s.send_with_files(chat_id.as_deref(), &content, &model, &files, sink(on_event))
    })
    .await
}

#[tauri::command]
pub async fn chat_edit(
    state: State<'_, ChatState>,
    chat_id: String,
    message_id: String,
    content: String,
    model: String,
    on_event: Channel<Value>,
) -> Result<Value, String> {
    off_main(state.service(), "chat_edit", TASK, move |s| {
        s.edit(&chat_id, &message_id, &content, &model, sink(on_event))
    })
    .await
}

#[tauri::command]
pub async fn chat_regenerate(
    state: State<'_, ChatState>,
    chat_id: String,
    model: String,
    on_event: Channel<Value>,
) -> Result<Value, String> {
    off_main(state.service(), "chat_regenerate", TASK, move |s| {
        s.regenerate(&chat_id, &model, sink(on_event))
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

#[tauri::command]
pub async fn chat_export(
    state: State<'_, ChatState>,
    id: String,
    format: String,
    text: Option<String>,
) -> Result<Value, String> {
    off_main(state.service(), "chat_export", TASK, move |s| {
        s.export(&id, &format, text.as_deref())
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

#[tauri::command]
pub async fn chat_lookup_answer(
    state: State<'_, ChatState>,
    chat_id: String,
    lookup_id: String,
    allow: bool,
) -> Result<bool, String> {
    off_main(state.service(), "chat_lookup_answer", TASK, move |s| {
        s.answer_lookup(&chat_id, &lookup_id, allow)
    })
    .await
}
