//! Chat logic behind the Chat page, independent of Tauri so it can be tested against a fake
//! Ollama. [`crate::chat::bridge`] wraps each method in a Tauri command.
//!
//! Ported from LOCAL's `server/routes/chat-stream.js` and `chats.js`: send, edit the last
//! message, regenerate and stop, with the same persistence order, the same history sent to
//! Ollama, the same stored assistant message and the same plain-English errors. The webview
//! contract is `docs/architecture/2026-12-09-phase2c-chat-contract.md`.
//!
//! A turn: the user message is saved, `start` is sent, the turn streams on its own thread
//! (`stream_chat` blocks), the assistant message is saved (stopped and failed replies too) and
//! `saved` is sent. One turn per chat at a time; each holds a [`CancelToken`] for `stop`.
//!
//! Since 2d-1 a turn uses the settings as LOCAL's `resolveModel` and `makeRequest` do: the
//! default model when none is named, the system prompt, the model's thinking switch and its
//! generation options (see [`crate::settings::service::resolve_setup`]).
//!
//! Since 2d-2 a message may carry attachments (upload ids, LOCAL's `resolveNewAttachments`
//! and `markSent`); the history sent to Ollama includes their text and images
//! ([`crate::uploads::service::expand_history`]). Uploads live beside the chats, in
//! `<data>/uploads`.
//!
//! Since S6a editing and regenerating keep the old version (`observatory_chats::branches`): the
//! chat's `messages` stay the conversation shown, and the versions not shown live under the
//! additive `branches` key. Any of your messages can be edited; [`ChatService::switch_version`]
//! shows another version. `chat_get`, `start` and `saved` carry `versions` for the page.
//!
//! Since S5 the model server is reached through the [`InferenceProvider`] trait (D21; Ollama
//! is its only implementation), each reply knows its effective context
//! ([`observatory_ollama::ContextLimits`]), records a pre-send estimate, flags a possible
//! truncation, shows its retries, and may send summaries in place of older messages
//! (`compact.rs`, `crate::chat::context`). Events go to the in-session event log
//! (`crate::events`).

use crate::applog::Logger;
use crate::chat::context::ContextPolicy;
use crate::events::EventLog;
use crate::paths::AppPaths;
use crate::permissions::confirm::NoDialog;
use crate::permissions::engine::{PermissionEngine, PolicyState};
use crate::permissions::model::Capability;
use crate::remote_ollama::{self, check_model_id};
use crate::settings::service::{Setup, resolve_setup};
use crate::skills::session::{SkillAudit, SkillSession};
use crate::skills::store::SkillStore;
use crate::uploads::service::{self as upload_service, ALREADY_SENT, MISSING};
use observatory_chats::{
    Chat, ChatStore, ChatSummary, JsonValue, Message, SentMark, SettingsStore, UploadStore,
    is_valid_chat_id, is_valid_message_id,
};
use observatory_ollama::{
    CancelToken, ContextLimits, InferenceProvider, ModelDetails, OllamaClient, OllamaProvider,
    StreamConfig,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

pub use ask::Answer;
#[cfg(test)]
pub use ask::CHANGE_DENIED as CHANGE_DENIED_TEXT;
pub use checks::check_model_name;
use checks::{
    check_chat_id, check_message, first_message_title, is_summary_only, message_json, store_error,
};
pub(crate) use checks::{check_text, en_gb, js_is_blank, js_len};
#[cfg(test)]
pub(crate) use turn::{MAX_TOOL_CALLS_PER_RESPONSE, limit_tool_calls, run_tool_with_timeout};
pub use turn::{extra_stats_object, stats_object};

/// LOCAL's `MAX_MESSAGE_CHARS`.
pub const MAX_MESSAGE_CHARS: usize = 200_000;
/// LOCAL's `MAX_TITLE_CHARS`.
pub const MAX_TITLE_CHARS: usize = 120;
/// LOCAL's limit on search text.
pub const MAX_SEARCH_CHARS: usize = 200;

pub const BUSY: &str = "A reply is already being written in this chat";
pub const NOT_FOUND: &str = "Chat not found";
/// The chat's reply did not stop in time, so the chat was not moved to the trash.
pub const STILL_STOPPING: &str =
    "The reply in this chat is still stopping, so the chat was not deleted. Try again in a moment.";
/// S6a: any of your messages can be edited; this one is no longer in the conversation shown.
pub const EDIT_GONE: &str = "That message is no longer in this chat";
/// Only your own messages can be edited (a reply is regenerated instead).
pub const ONLY_YOURS: &str = "Only your own messages can be edited";
/// The reply to answer again, or to replay, is not there (any more).
pub const REPLY_GONE: &str = "That reply is no longer in this chat";
pub const NOTHING_TO_REGENERATE: &str = "Nothing to regenerate";

/// Receives the turn's stream events (`start`, Ollama's turn events, `saved`), in order.
pub type Sink = Box<dyn FnMut(Value) + Send>;

/// One row of the chat list as the webview gets it (snake_case, per the contract).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SummaryDto {
    pub id: String,
    pub title: String,
    pub model: String,
    pub updated_at: String,
    pub created_at: String,
    pub message_count: usize,
    pub snippet: Option<String>,
    /// Observatory's own: pinned to the top of the list (`pinned: true` in the chat file).
    pub pinned: bool,
    /// S1a: the file is from a newer version and is never saved over here. Sent only when
    /// true, so the usual row is unchanged.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
}

impl From<ChatSummary> for SummaryDto {
    fn from(s: ChatSummary) -> Self {
        Self {
            read_only: s.read_only,
            id: s.id,
            title: s.title,
            model: s.model,
            updated_at: s.updated_at,
            created_at: s.created_at,
            message_count: s.message_count,
            snippet: s.snippet,
            pinned: s.pinned,
        }
    }
}

fn summary_of(chat: &Chat) -> SummaryDto {
    chat.summary().into()
}

/// S6a: `{ <message id>: { index, count, ids } }` for every shown message that has other
/// versions (index is 1-based; ids are every version's id, oldest first), and `end`:
/// `{ after, ids }` for versions stored after the last message shown. Empty when none.
pub(crate) fn versions_json(chat: &Chat) -> Value {
    let mut map = serde_json::Map::new();
    for v in chat.versions() {
        map.insert(
            v.message_id.clone(),
            json!({ "index": v.index, "count": v.count, "ids": v.ids }),
        );
    }
    // Versions after the last message shown (a regenerate that never produced a reply), under
    // a key no message id can have: the page offers to show one again.
    if let Some((after, ids)) = chat.hidden_after_end() {
        map.insert("end".to_owned(), json!({ "after": after, "ids": ids }));
    }
    Value::Object(map)
}

/// Where the reply to answer again is in the conversation shown: `reply`, or the last message when
/// that is a reply (`None` when the last message is a question).
fn reply_index(chat: &Chat, reply: Option<&str>) -> Result<Option<usize>, String> {
    let messages = chat.messages();
    match reply {
        None => Ok(messages
            .last()
            .filter(|m| m.role() == "assistant")
            .map(|_| messages.len() - 1)),
        Some(id) => messages
            .iter()
            .position(|m| m.id() == id && m.role() == "assistant")
            .map(Some)
            .ok_or_else(|| REPLY_GONE.to_owned()),
    }
}

/// The chat as the page gets it: the stored chat without the versions not shown (they can be
/// large and the page only needs `versions`).
fn page_chat(chat: &Chat) -> Value {
    let mut value = chat.to_value().to_serde_json();
    if let Some(o) = value.as_object_mut() {
        o.remove(observatory_chats::BRANCHES);
    }
    value
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ModelInfo {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// Whether the model runs on the other computer; `machine` is then its address, which is
    /// what a summary is bound to (H8).
    pub remote: bool,
    /// Whether it belongs to a compatible server, on this PC or another computer (stage 7).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub server: bool,
    pub size_bytes: Option<u64>,
    pub family: Option<String>,
    pub parameter_size: Option<String>,
    pub quantization: Option<String>,
}

impl ModelInfo {
    /// A model from the list with the other computer in use, as the page gets it.
    pub fn listed(model: remote_ollama::ListedModel) -> Self {
        Self {
            display_name: model.display_name().map(str::to_owned),
            server: model.server,
            machine: Some(model.machine),
            remote: model.remote,
            name: model.id,
            size_bytes: model.info.size,
            family: model.info.family,
            parameter_size: model.info.parameter_size,
            quantization: model.info.quantization,
        }
    }
}

/// `chat_models`' answer. Ollama being off is an answer, not an error.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ModelsReply {
    pub reachable: bool,
    pub version: Option<String>,
    pub models: Vec<ModelInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_error: Option<String>,
    /// Why the compatible server's models are missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_error: Option<String>,
    pub error: Option<String>,
}

/// A running turn: its Stop switch, and the workspace folders it may change (set once the
/// turn's setup is known; empty for a turn that changes no files).
struct RunningTurn {
    cancel: CancelToken,
    folders: Vec<String>,
}

type Running = Arc<Mutex<HashMap<String, RunningTurn>>>;

/// Review (M3 follow-up): which workspace folders running replies may change, for Settings ›
/// Data, which must not delete a running reply's Undo records.
#[derive(Clone, Default)]
pub struct RunningTurns(Running);

impl RunningTurns {
    /// Whether a running reply may change files in `folder` (`""`: whether any running reply
    /// may change files at all, since records with no known folder can't be told apart).
    pub fn in_folder(&self, folder: &str) -> bool {
        lock(&self.0).values().any(|t| {
            t.folders.iter().any(|f| {
                folder.is_empty()
                    || if cfg!(windows) {
                        f.eq_ignore_ascii_case(folder)
                    } else {
                        f == folder
                    }
            })
        })
    }

    /// Whether a reply is running in `chat` (whatever it may change). A record still marked
    /// "writing" whose chat has no running reply was interrupted.
    pub fn chat_running(&self, chat: &str) -> bool {
        lock(&self.0).contains_key(chat)
    }

    /// A running reply in `chat_id` that may change `folders` (tests elsewhere).
    #[cfg(test)]
    pub fn start_for_test(&self, chat_id: &str, folders: &[&str]) {
        lock(&self.0).insert(
            chat_id.to_owned(),
            RunningTurn {
                cancel: CancelToken::new(),
                folders: folders.iter().map(|f| (*f).to_owned()).collect(),
            },
        );
    }

    #[cfg(test)]
    pub fn stop_for_test(&self, chat_id: &str) {
        lock(&self.0).remove(chat_id);
    }
}

/// The effective context of a request. Ollama: the `num_ctx` sent, else the model's own, else
/// what is loaded (asked of Ollama only then), else Ollama's default. A compatible server: what
/// it reports, else the "Context length" setting.
fn context_limits(
    destination: &remote_ollama::Destination,
    options: &serde_json::Map<String, Value>,
    wire_details: &ModelDetails,
    cancel: &CancelToken,
) -> ContextLimits {
    destination
        .provider()
        .context_limits_cancellable(wire_details, options, cancel)
}

/// A panic elsewhere never leaves the running-turn map half changed, so carry on.
fn lock(running: &Running) -> MutexGuard<'_, HashMap<String, RunningTurn>> {
    running
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Marks a chat busy while it lives; removes the mark when dropped, including on panic.
struct TurnGuard {
    running: Running,
    chat_id: String,
    cancel: CancelToken,
}

impl TurnGuard {
    /// The workspace folders this turn may change (see [`RunningTurns`]).
    fn set_folders(&self, folders: &[String]) {
        if let Some(t) = lock(&self.running).get_mut(&self.chat_id) {
            t.folders = folders.to_vec();
        }
    }
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        lock(&self.running).remove(&self.chat_id);
    }
}

/// The page's options for one Send (see [`ChatService::send_message`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct SendOptions<'a> {
    pub continued_from: Option<&'a str>,
    pub approves_plan: Option<&'a str>,
    pub check_only: bool,
    /// S16: the collections a new chat may search. An existing chat has its own saved choice.
    pub knowledge: &'a [String],
    /// S18a: a question from the quick ask box (see `quick.rs`).
    pub quick: Option<quick::Ask<'a>>,
}

/// Everything a turn needs once its chat is ready (user message saved, or reply dropped).
struct TurnPlan {
    chat: Chat,
    setup: Setup,
    guard: TurnGuard,
    user_message: Option<Message>,
    replaced_id: Option<String>,
    /// Skills for this reply (a `/name` was checked before anything was saved).
    skills: SkillSession,
    /// S5: the context this reply runs in (never the trained length).
    limits: ContextLimits,
    /// S15: what a new branch ended ("Allow for this chat", Bypass), for the page.
    permissions_note: Option<String>,
}

pub struct ChatService {
    /// Shared with the import and backup services (one store instance per kind, review 02 R2),
    /// so their per-chat and upload locks are the same locks.
    store: Arc<ChatStore>,
    uploads: Arc<UploadStore>,
    /// S3: deleted chats go here for 30 days (`data/trash.rs`).
    trash: Arc<crate::data::trash::Trash>,
    /// S3 (D13): where "Export chat…" asks for a folder, and the folders chosen this session.
    picker: Option<Arc<dyn crate::data::picker::FolderPicker>>,
    chosen: Arc<crate::data::picker::ChosenFolders>,
    /// The data folder (exports chosen inside it must be the exports folder).
    data_dir: std::path::PathBuf,
    backups_dir: std::path::PathBuf,
    settings: Arc<SettingsStore>,
    /// Not used for inference: only handed to the Skills page (see [`ChatService::client`]).
    client: OllamaClient,
    /// S5 (D21): everything the main chat asks of the model server goes through this (Ollama,
    /// local): health, the model list, model details and the effective context, the request
    /// body, the reply stream and summaries. ("What was sent" rebuilds a body offline with the
    /// same Ollama wire builder, `build_chat_request`, that `OllamaProvider` uses.)
    provider: Arc<dyn InferenceProvider>,
    config: StreamConfig,
    /// S5: estimate, warning and truncation thresholds.
    policy: ContextPolicy,
    /// S5: the in-session event log (the app's shared one; tests get their own).
    events: Arc<EventLog>,
    running: Running,
    /// Where turns are logged (ids, model, timings, counts; never any text).
    log: Option<Arc<Logger>>,
    /// `<data>/skills`, re-read for every reply.
    skills: Arc<SkillStore>,
    /// `<data>/skills-audit.jsonl`.
    audit: Arc<SkillAudit>,
    /// `<data>/exports` ("Export chat…").
    exports: std::path::PathBuf,
    /// Lookups waiting for the owner's Allow or Deny, by chat id ("Ask before each lookup").
    asks: ask::Asks,
    /// How long a lookup waits for an answer before it counts as denied.
    ask_timeout: std::time::Duration,
    #[cfg(test)]
    bench_workspace: Option<(std::path::PathBuf, crate::bench::Approvals)>,
    /// The permission engine (S2b): every tool call is decided here, right before it runs.
    permissions: Arc<PermissionEngine>,
    /// H2: the model's file changes, kept so each can be undone (`<data>/checkpoints`).
    checkpoints: Arc<crate::dev::checkpoints::CheckpointStore>,
    workspace_context: Arc<crate::dev::context::Cache>,
    /// D20: the plug-ins (local tool servers) that are set up and running.
    pub(crate) plugins: Arc<crate::mcp::manager::Manager>,
    /// S16: knowledge collections (`<data>/knowledge`).
    knowledge: Arc<crate::knowledge::KnowledgeService>,
    /// H7: the notes about each project and about me (`<data>/memory`).
    memory: Arc<crate::memory::MemoryService>,
    pub(crate) game: Arc<crate::game_mode::GameMode>,
    /// S18a: which of this PC's models can chat, and one quick ask starting at a time.
    quick: quick::State,
    pub(crate) gpu: std::sync::OnceLock<observatory_core::gpu::GpuReader>,
}

impl ChatService {
    /// The app's chat service over the folders in `paths` (chats, uploads, skills, the skill
    /// audit log and exports; see `paths.rs`).
    pub fn open(
        paths: &AppPaths,
        settings: Arc<SettingsStore>,
        client: OllamaClient,
        config: StreamConfig,
    ) -> Result<Self, String> {
        let store = ChatStore::open(&paths.data).map_err(|e| e.to_string())?;
        Ok(Self::with_paths(paths, store, settings, client, config))
    }

    /// For tests: a service over `store`'s data folder (the store's parent folder).
    #[cfg(test)]
    pub fn new(
        store: ChatStore,
        settings: Arc<SettingsStore>,
        client: OllamaClient,
        config: StreamConfig,
    ) -> Self {
        let data_dir = store.dir().parent().unwrap_or(store.dir()).to_path_buf();
        Self::with_paths(&AppPaths::under(data_dir), store, settings, client, config)
    }

    fn with_paths(
        paths: &AppPaths,
        store: ChatStore,
        settings: Arc<SettingsStore>,
        client: OllamaClient,
        config: StreamConfig,
    ) -> Self {
        // LOCAL keeps uploads beside the chats; the crate derives `uploads/` from the data
        // folder exactly as `paths.rs` does (pinned by a test there).
        let uploads = Arc::new(UploadStore::new(&paths.data));
        // The client is loopback-only and Ollama declares itself local, so this cannot fail.
        let provider: Arc<dyn InferenceProvider> =
            Arc::new(OllamaProvider::new(client.clone()).expect("Ollama is a local provider"));
        let game: Arc<crate::game_mode::GameMode> = Arc::default();
        let knowledge = Arc::new(crate::knowledge::KnowledgeService::new(
            paths.knowledge.clone(),
            Arc::clone(&settings),
            client.clone(),
            Arc::clone(&game),
        ));
        Self {
            store: Arc::new(store),
            uploads,
            trash: Arc::new(crate::data::trash::Trash::new(paths.trash.clone())),
            picker: None,
            chosen: Arc::default(),
            data_dir: paths.data.clone(),
            backups_dir: paths.backups.clone(),
            skills: Arc::new(SkillStore::new(paths.skills.clone())),
            audit: Arc::new(SkillAudit::new(paths)),
            exports: paths.exports.clone(),
            asks: Arc::default(),
            ask_timeout: ask::ASK_TIMEOUT,
            #[cfg(test)]
            bench_workspace: None,
            // No window, no confirmation: every raise is refused until the app gives the
            // service its native confirmer (`with_confirmer`, from main.rs via start-up).
            permissions: Arc::new(PermissionEngine::new(Arc::new(NoDialog))),
            game,
            knowledge,
            quick: quick::State::default(),
            memory: Arc::new(crate::memory::MemoryService::new(
                paths.memory.clone(),
                client.clone(),
            )),
            gpu: std::sync::OnceLock::new(),
            checkpoints: Arc::new(crate::dev::checkpoints::CheckpointStore::new(
                paths.checkpoints.clone(),
            )),
            workspace_context: Arc::new(crate::dev::context::Cache::new(
                paths.workspace_embeddings.clone(),
            )),
            plugins: crate::mcp::manager::Manager::new(
                Arc::clone(&settings),
                paths.plugins.clone(),
                paths.plugins_key.clone(),
            ),
            settings,
            client,
            provider,
            config,
            policy: ContextPolicy::default(),
            events: Arc::new(EventLog::default()),
            running: Arc::default(),
            log: None,
        }
    }

    /// Records events in `events` (the app passes its one shared log).
    pub fn with_events(mut self, events: Arc<EventLog>) -> Self {
        self.plugins.set_events(Arc::clone(&events));
        self.events = events;
        self
    }

    /// The event log this service writes to.
    #[cfg(test)]
    pub fn events(&self) -> &EventLog {
        &self.events
    }

    /// Changes the S5 thresholds (tests).
    #[cfg(test)]
    pub fn with_policy(mut self, policy: ContextPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Which folders running replies may change (Settings › Data won't delete their Undo
    /// records meanwhile).
    pub(crate) fn running_turns(&self) -> RunningTurns {
        RunningTurns(Arc::clone(&self.running))
    }

    /// M3: the Undo records and workspace search vectors, for Settings › Data (their sizes per
    /// folder and their cleanup go through the same stores and locks as the chats).
    pub(crate) fn recovery_stores(
        &self,
    ) -> (
        Arc<crate::dev::checkpoints::CheckpointStore>,
        Arc<crate::dev::context::Cache>,
    ) {
        (
            Arc::clone(&self.checkpoints),
            Arc::clone(&self.workspace_context),
        )
    }

    /// The permission engine shared with the permission commands.
    pub fn permissions(&self) -> Arc<PermissionEngine> {
        Arc::clone(&self.permissions)
    }

    /// Sets how raises are confirmed: the native dialog in the app, scripted answers in tests.
    /// Only Rust start-up code and tests call this; nothing the page sends reaches it.
    pub fn with_confirmer(
        mut self,
        confirmer: Arc<dyn crate::permissions::confirm::Confirmer>,
    ) -> Self {
        self.permissions = Arc::new(PermissionEngine::new(confirmer));
        self
    }

    #[cfg(test)]
    pub(crate) fn with_bench_workspace(
        mut self,
        path: std::path::PathBuf,
        approvals: crate::bench::Approvals,
    ) -> Self {
        self.bench_workspace = Some((path, approvals));
        self
    }

    /// A chat's title, `None` when there is no such chat.
    pub(crate) fn chat_title(&self, id: &str) -> Result<Option<String>, String> {
        check_chat_id(id)?;
        Ok(self
            .store
            .get(id)
            .map_err(store_error)?
            .map(|c| c.title().to_owned()))
    }

    /// The reply's setup under the chat's profile (S2b): file lookups are offered only when the
    /// profile grants Read, there is a usable workspace folder and the model can use tools.
    /// `chat` `None` is the next new chat. Each call is decided again when it runs.
    fn with_profile(&self, mut setup: Setup, chat: Option<&str>) -> Setup {
        let (profile, _) = self.permissions.profile_for(chat, &setup.settings);
        setup.developer = profile.grants_capability(Capability::Read)
            && !setup.folders.is_empty()
            && setup.can_call_tools();
        setup.permission_mode = self.permissions.mode_for(chat, &setup.settings);
        use crate::dev::effort::Effort;
        let settings = &setup.settings;
        setup.agent =
            Effort::for_chat(settings, chat).bundle(settings, &setup.details.name, &setup.tools);
        setup.max_lookups = setup.agent.lookups;
        // H2: the write tools only with Developer mode on and a profile that grants Write.
        setup.edits = setup.developer
            && profile.grants_capability(Capability::Write)
            && setup.permission_mode != crate::permissions::mode::Mode::Plan;
        setup.reads = setup.developer;
        setup.commands = setup.developer
            && (setup.edits || setup.permission_mode == crate::permissions::mode::Mode::Plan);
        // D20: a plug-in needs the Coding profile, but no workspace folder. Never for a model
        // on another computer: a result would leave this PC.
        if profile.grants_capability(Capability::Read)
            && !setup.destination().remote
            && setup.can_call_tools()
        {
            setup.plugins = self.wanted_plugins(
                &setup.settings,
                chat,
                setup.permission_mode == crate::permissions::mode::Mode::Plan,
            );
        }
        self.set_memory(&mut setup, profile);
        if setup.destination().remote {
            if setup.permission_mode == crate::permissions::mode::Mode::Bypass {
                setup.permission_mode = crate::permissions::mode::Mode::Manual;
            }
            let access = setup
                .destination()
                .workspace_access(&self.settings, &setup.settings)
                .unwrap_or_default();
            let has = |cap| {
                profile.grants_capability(cap)
                    && setup.folders.iter().any(|f| access.includes(cap, f))
            };
            let tools = setup.can_call_tools();
            let plan = setup.permission_mode == crate::permissions::mode::Mode::Plan;
            setup.reads = tools && has(Capability::Read);
            setup.edits = tools && !plan && has(Capability::Write);
            setup.commands = tools && has(Capability::Execute);
            setup.developer = setup.reads || setup.edits || setup.commands;
            setup.folders.retain(|f| {
                (setup.reads && access.includes(Capability::Read, f))
                    || (setup.edits && access.includes(Capability::Write, f))
                    || (setup.commands && access.includes(Capability::Execute, f))
            });
            let offered = [
                (setup.reads, Capability::Read),
                (setup.edits, Capability::Write),
                (setup.commands, Capability::Execute),
            ];
            setup.remote_grants = Vec::new();
            for (_, cap) in offered.into_iter().filter(|(on, _)| *on) {
                for folder in setup.folders.iter().filter(|f| access.includes(cap, f)) {
                    setup.remote_grants.push((cap, folder.clone()));
                }
            }
        }
        setup
    }

    /// Review §4 (2026-12-17): the folders this reply can change files in, so only those count
    /// as busy for Settings › Data's Undo cleanup. A Chat Only or read-only reply changes
    /// nothing; another computer only where you allowed it to write.
    fn writable_folders(&self, setup: &Setup) -> Vec<String> {
        if !setup.edits {
            return Vec::new();
        }
        if !setup.destination().remote {
            return setup.folders.clone();
        }
        let access = setup
            .destination()
            .workspace_access(&self.settings, &setup.settings)
            .unwrap_or_default();
        setup
            .folders
            .iter()
            .filter(|f| access.includes(Capability::Write, f))
            .cloned()
            .collect()
    }

    fn turn_policy(
        &self,
        chat: &str,
        setup: &Setup,
        settings: Option<&observatory_chats::Settings>,
    ) -> PolicyState {
        let mut state = self.permissions.state_for(Some(chat), settings);
        if setup.destination().remote {
            if state.mode == crate::permissions::mode::Mode::Bypass {
                state.mode = crate::permissions::mode::Mode::Manual;
            }
            state.remote = Some(
                settings
                    .and_then(|s| setup.destination().workspace_access(&self.settings, s))
                    .unwrap_or_default(),
            );
            // An in-flight reply keeps the folders disclosed when it started.
            state.workspace.retain(|f| setup.folders.contains(f));
        }
        state
    }

    /// Logs every finished turn to `log`.
    pub fn with_logger(mut self, log: Arc<Logger>) -> Self {
        self.plugins.set_log(Arc::clone(&log));
        self.log = Some(log);
        self
    }

    /// The folder picker "Export chat…" uses, and the session's list of chosen folders.
    pub fn with_picker(
        mut self,
        picker: Arc<dyn crate::data::picker::FolderPicker>,
        chosen: Arc<crate::data::picker::ChosenFolders>,
    ) -> Self {
        self.knowledge.set_picker(Arc::clone(&picker));
        self.picker = Some(picker);
        self.chosen = chosen;
        self
    }

    /// D20: the system file window, for choosing a plug-in's program.
    pub(crate) fn picker(&self) -> Option<Arc<dyn crate::data::picker::FolderPicker>> {
        self.picker.clone()
    }

    #[cfg(test)]
    pub fn store(&self) -> &ChatStore {
        &self.store
    }

    /// The chat store, upload store and trash, shared with the import and backup services.
    pub fn shared(
        &self,
    ) -> (
        Arc<ChatStore>,
        Arc<UploadStore>,
        Arc<crate::data::trash::Trash>,
    ) {
        (
            Arc::clone(&self.store),
            Arc::clone(&self.uploads),
            Arc::clone(&self.trash),
        )
    }

    pub fn trash(&self) -> &crate::data::trash::Trash {
        &self.trash
    }

    /// Attached files (the upload commands use the same store).
    pub fn uploads(&self) -> &UploadStore {
        &self.uploads
    }

    /// The skills folder and audit log (the Skills page uses the same ones).
    pub fn skills_parts(&self) -> (Arc<SkillStore>, Arc<SkillAudit>) {
        (Arc::clone(&self.skills), Arc::clone(&self.audit))
    }

    /// The settings and Ollama (the Skills and Developer pages use the same ones).
    pub fn settings_store(&self) -> Arc<SettingsStore> {
        Arc::clone(&self.settings)
    }

    /// The loopback client for the Skills page, which only reads one model's details to size
    /// the skills memory (no inference; see `skills::service`).
    pub fn client(&self) -> OllamaClient {
        self.client.clone()
    }

    // ---- Models and the chat list -------------------------------------------------------

    /// Installed local models. Never an error: when Ollama is off, `reachable` is false.
    pub fn models(&self) -> ModelsReply {
        if let Ok(settings) = self.settings.get()
            && remote_ollama::any_connection(&settings)
        {
            let catalog = remote_ollama::catalog(&self.settings, &settings, &self.client);
            return ModelsReply {
                reachable: catalog.reachable,
                version: catalog.version,
                models: catalog.models.into_iter().map(ModelInfo::listed).collect(),
                error: catalog.error,
                remote_error: catalog.remote_error,
                server_error: catalog.server_error,
            };
        }
        let version = match self.provider.health() {
            Ok(h) => h.version,
            Err(e) => {
                return ModelsReply {
                    reachable: false,
                    version: None,
                    models: Vec::new(),
                    remote_error: None,
                    server_error: None,
                    error: Some(e.message),
                };
            }
        };
        let (models, error) = match self.provider.list_models() {
            Ok(list) => (list, None),
            Err(e) => (Vec::new(), Some(e.message)),
        };
        ModelsReply {
            reachable: true,
            version,
            models: models
                .into_iter()
                .map(|m| ModelInfo {
                    name: m.name,
                    machine: Some("This computer".to_owned()),
                    remote: false,
                    server: false,
                    display_name: None,
                    size_bytes: m.size,
                    family: m.family,
                    parameter_size: m.parameter_size,
                    quantization: m.quantization,
                })
                .collect(),
            error,
            remote_error: None,
            server_error: None,
        }
    }

    /// Every chat newest first, or with a query, LOCAL's search (title or message text).
    ///
    /// S6a: the list comes from the chat index (only changed files are read). A search that a
    /// newer search overtakes stops early and answers an empty list; the page only shows the
    /// answer to its latest request.
    pub fn list(&self, query: Option<&str>) -> Result<Vec<SummaryDto>, String> {
        let list = match query {
            Some(q) => {
                check_text(q, "Search", MAX_SEARCH_CHARS, true)?;
                self.store
                    .search_cancellable(q)
                    .map(Option::unwrap_or_default)
            }
            None => self.store.list(),
        }
        .map_err(store_error)?;
        Ok(list.into_iter().map(Into::into).collect())
    }

    /// S6a: saves the chat index now (at exit; lists save it at most every 30 s).
    pub fn flush_index(&self) {
        self.store.flush_index();
    }

    /// `{ chat, busy, asking, versions }`: the chat as stored (or `null`; without the versions
    /// not shown), whether a reply is being written in it right now (LOCAL's
    /// `GET /api/chats/:id`), and S6a's `versions` (see [`versions_json`]).
    pub fn get(&self, id: &str) -> Result<Value, String> {
        check_chat_id(id)?;
        let chat = self.store.get(id).map_err(store_error)?;
        Ok(self.get_reply(id, chat.as_ref()))
    }

    fn get_reply(&self, id: &str, chat: Option<&Chat>) -> Value {
        let chat_ref = chat;
        let read_only = chat.and_then(Chat::read_only_reason);
        let versions = chat.map_or(json!({}), versions_json);
        let chat = chat.map_or(Value::Null, page_chat);
        let mut reply = json!({ "chat": chat, "busy": self.is_busy(id), "asking": self.asking(id),
            "versions": versions });
        // S1a: a chat from a newer version opens read-only; the page says why. Only when so.
        if let Some(reason) = read_only {
            reply["readOnly"] = Value::from(reason);
        }
        // S6a review: saved versions that could not be read are set aside, never lost; one line.
        if let Some(notice) = chat_ref.and_then(Chat::versions_notice) {
            reply["versionsNotice"] = Value::from(notice);
        }
        reply
    }

    /// Gives uploads back after a message that held them could not be saved (best effort: a
    /// failure is logged, and the file then reads as sent, as before).
    fn unmark_sent(&self, ids: &[String], chat_id: &str) {
        for id in ids {
            if let Err(e) = self.uploads.unmark_sent(id, chat_id) {
                let text = format!("Could not give back attachment {id}: {e}");
                eprintln!("{text}");
                if let Some(log) = &self.log {
                    log.error(
                        "chat",
                        "attachment not given back",
                        &[
                            ("chat", chat_id.into()),
                            ("upload", id.as_str().into()),
                            ("error", crate::applog::text(e)),
                        ],
                    );
                }
            }
        }
    }

    /// Whether a reply is being written in this chat.
    pub fn is_busy(&self, chat_id: &str) -> bool {
        lock(&self.running).contains_key(chat_id)
    }

    /// Whether a reply is being written in any chat (the Models page's test waits for none).
    pub fn any_busy(&self) -> bool {
        !lock(&self.running).is_empty()
    }

    /// A new empty chat. An empty model name is allowed (no model chosen yet).
    pub fn create(&self, model: &str) -> Result<Value, String> {
        if !model.is_empty() {
            check_model_id(model)?;
        }
        let chat = self.store.create(model).map_err(store_error)?;
        Ok(chat.to_value().to_serde_json())
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<SummaryDto, String> {
        check_chat_id(id)?;
        check_text(title, "Title", MAX_TITLE_CHARS, false)?;
        let chat = self.store.rename(id, title).map_err(store_error)?;
        chat.map(|c| summary_of(&c))
            .ok_or_else(|| NOT_FOUND.to_owned())
    }

    /// Moves a chat into the trash (S3, D10), stopping its reply first if one is running.
    /// `false` if it did not exist. The files sent in it go with it, and come back with it.
    pub fn delete(&self, id: &str) -> Result<bool, String> {
        self.delete_within(id, std::time::Duration::from_secs(3))
    }

    /// [`Self::delete`] with the wait for a stopped reply as a parameter (tests shorten it).
    /// A reply still running when the wait runs out refuses the delete: moving the chat then
    /// would race the reply's own save, which could bring the chat back or lose its text.
    fn delete_within(&self, id: &str, wait: std::time::Duration) -> Result<bool, String> {
        check_chat_id(id)?;
        self.stop(id);
        // Wait for the stopped reply to save (or drop) its partial text, so the chat file is
        // final before it moves.
        let deadline = std::time::Instant::now() + wait;
        while self.is_busy(id) {
            if std::time::Instant::now() >= deadline {
                return Err(STILL_STOPPING.to_owned());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let moved = self.trash.move_chat(&self.store, &self.uploads, id)?;
        // S2b: its session profile and approvals end with it; a restored chat starts from the
        // default profile (a chat file never carries permissions).
        self.permissions.forget_chat(id);
        Ok(moved)
    }

    /// Stops the chat's running reply. `true` if one was running.
    pub fn stop(&self, chat_id: &str) -> bool {
        match lock(&self.running).get(chat_id) {
            Some(turn) => {
                turn.cancel.cancel();
                true
            }
            None => false,
        }
    }

    /// At exit: stops every running reply, as Stop does, and waits up to `wait` until each
    /// has saved its partial text (`stopped: true`). Returns how many were stopped and how
    /// many were still running when the wait ran out (those are lost with the process).
    pub fn stop_all(&self, wait: std::time::Duration) -> (usize, usize) {
        let stopped = {
            let running = lock(&self.running);
            for turn in running.values() {
                turn.cancel.cancel();
            }
            running.len()
        };
        let deadline = std::time::Instant::now() + wait;
        loop {
            let left = lock(&self.running).len();
            if left == 0 || std::time::Instant::now() >= deadline {
                return (stopped, left);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    // ---- Turns --------------------------------------------------------------------------

    /// Marks the chat busy, or refuses if a reply is already being written in it.
    fn claim(&self, chat_id: &str) -> Result<TurnGuard, String> {
        let mut running = lock(&self.running);
        if running.contains_key(chat_id) {
            return Err(BUSY.to_owned());
        }
        let cancel = CancelToken::new();
        running.insert(
            chat_id.to_owned(),
            RunningTurn {
                cancel: cancel.clone(),
                folders: Vec::new(),
            },
        );
        Ok(TurnGuard {
            running: Arc::clone(&self.running),
            chat_id: chat_id.to_owned(),
            cancel,
        })
    }

    /// LOCAL's `resolveModel`: the named model (or the default one from the settings when the
    /// name is empty) must be valid, installed and local; the settings decide the system
    /// prompt, thinking and generation options.
    ///
    /// S5: also the effective context (the `num_ctx` sent, else the model's, else the loaded
    /// copy's, else Ollama's default; never the trained length). It becomes the reply's
    /// `contextLimit`, so the meter and the skills budget use the real window.
    fn resolve_model(&self, requested: &str) -> Result<(Setup, ContextLimits), String> {
        self.resolve_model_cancellable(requested, &CancelToken::new())
    }

    fn resolve_model_cancellable(
        &self,
        requested: &str,
        cancel: &CancelToken,
    ) -> Result<(Setup, ContextLimits), String> {
        let settings = self.settings.get().map_err(store_error)?;
        let (model, destination) = remote_ollama::resolve_model_cancellable(
            &self.settings,
            &settings,
            &self.client,
            requested,
            cancel,
        )?;
        let mut details = destination
            .provider()
            .model_details_cancellable(remote_ollama::model_name(&model), cancel)
            .map_err(|e| e.message)?;
        let wire_details = details.clone();
        details.name = model;
        let mut setup = resolve_setup(&settings, details);
        let limits = context_limits(&destination, &setup.options, &wire_details, cancel);
        if cancel.is_cancelled() {
            return Err("The model lookup was stopped.".into());
        }
        setup.destination = Some(destination);
        setup.context_limit = Some(limits.effective);
        Ok((setup, limits))
    }

    /// Sends a message without files (creating the chat when `chat_id` is `None`) and starts
    /// the reply. Returns the `start` event once it has been sent. The app itself calls
    /// [`Self::send_with_files`].
    #[cfg(test)]
    pub fn send(
        self: &Arc<Self>,
        chat_id: Option<&str>,
        content: &str,
        model: &str,
        sink: Sink,
    ) -> Result<Value, String> {
        self.send_with_files(chat_id, content, model, &[], sink)
    }

    /// [`Self::send`] with attachments (upload ids), as LOCAL's send route: the files are
    /// checked first, the message may then be empty, the files are marked sent in this chat
    /// and the message stores their public descriptions.
    #[cfg(test)]
    pub fn send_with_files(
        self: &Arc<Self>,
        chat_id: Option<&str>,
        content: &str,
        model: &str,
        attachments: &[String],
        sink: Sink,
    ) -> Result<Value, String> {
        self.send_continuing(chat_id, content, model, attachments, None, sink)
    }

    /// [`Self::send_with_files`] with `continued_from`: the chat a new chat was started from
    /// with its summary, which only decides the new chat's title.
    #[cfg(test)]
    pub fn send_continuing(
        self: &Arc<Self>,
        chat_id: Option<&str>,
        content: &str,
        model: &str,
        attachments: &[String],
        continued_from: Option<&str>,
        sink: Sink,
    ) -> Result<Value, String> {
        self.send_message(
            chat_id,
            content,
            model,
            attachments,
            SendOptions {
                continued_from,
                ..SendOptions::default()
            },
            sink,
        )
    }

    /// [`Self::send_continuing`] with the rest of the page's options: `approves_plan` (M7,
    /// Approve plan) binds the message to that plan, which must be the last reply and part of
    /// what the recipient gets; `check_only` runs every check before saving and returns
    /// `{ "checked": true }` without saving or sending anything.
    pub fn send_message(
        self: &Arc<Self>,
        chat_id: Option<&str>,
        content: &str,
        model: &str,
        attachments: &[String],
        options: SendOptions<'_>,
        sink: Sink,
    ) -> Result<Value, String> {
        let SendOptions {
            continued_from,
            approves_plan,
            check_only,
            knowledge: new_choice,
            quick,
        } = options;
        let new_choice = crate::knowledge::service::check_ids(new_choice)?;
        if approves_plan.is_some_and(|id| !is_valid_message_id(id)) {
            return Err("Invalid message id".to_owned());
        }
        let files = upload_service::resolve_new(&self.uploads, attachments)?;
        check_message(content, !files.is_empty())?;
        let (setup, limits) = self.resolve_model(model)?;
        // A question for another computer is saved with its connection, so a connection
        // with no lasting id is refused before anything is saved or a file is marked sent.
        switch::usable(setup.destination())?;
        let setup = match quick {
            Some(_) => quick::chat_only(setup, chat_id)?,
            None => self.with_profile(setup, chat_id),
        };
        if chat_id.is_none() {
            knowledge::check_local(&setup, &new_choice)?;
        }
        // A /name that isn't a turned-on skill is refused before anything is saved.
        let skills = self.skills_for(&setup, content, chat_id)?;
        // A check for a chat that doesn't exist yet creates nothing: there is no earlier
        // message to check, and no plan to approve.
        if check_only && chat_id.is_none() {
            if approves_plan.is_some() {
                return Err(switch::PLAN_GONE.to_owned());
            }
            return Ok(json!({ "checked": true }));
        }
        let chat = match chat_id {
            None => self
                .store
                .create(&setup.details.name)
                .map_err(store_error)?,
            Some(id) => {
                check_chat_id(id)?;
                self.store
                    .get(id)
                    .map_err(store_error)?
                    .ok_or_else(|| NOT_FOUND.to_owned())?
            }
        };
        // A chat from a newer Observatory can't take the message: say so before any file is
        // given to it (S1a review).
        if let Some(reason) = chat.read_only_reason() {
            return Err(reason);
        }
        if chat_id.is_some() {
            knowledge::check_local(&setup, &knowledge::chosen(&chat))?;
        }
        // Earlier messages for another machine wait for your choice before anything is saved.
        switch::check(&chat, chat.messages(), setup.destination())?;
        if let Some(plan) = approves_plan {
            switch::plan_visible(&chat, plan, setup.destination())?;
        }
        if check_only {
            return Ok(json!({ "checked": true }));
        }
        let guard = self.claim(chat.id())?;
        // S18a: what was chosen for the next new chat waits for the one opened in the window.
        if chat_id.is_none() && quick.is_none() {
            // The profile chosen before the chat existed becomes this chat's own.
            self.permissions.adopt_next_chat(chat.id());
            self.permissions.adopt_mode(&self.settings, chat.id())?;
            if setup
                .settings
                .get(crate::dev::effort::CHATS_KEY)
                .and_then(JsonValue::as_object)
                .is_some_and(|m| m.get("next").is_some())
            {
                self.settings
                    .update(|s| crate::dev::effort::adopt_next(s, chat.id()))
                    .map_err(store_error)?;
            }
        }
        let mut metas = Vec::with_capacity(files.len());
        let mut marked = Vec::with_capacity(files.len());
        for file in &files {
            let mark = match self.uploads.mark_sent(file.id(), chat.id()) {
                Ok(SentMark::Marked(upload)) => {
                    marked.push(file.id().to_owned());
                    metas.push(JsonValue::Object(upload.public_meta()));
                    continue;
                }
                Ok(SentMark::Missing) => MISSING.to_owned(),
                Ok(SentMark::AlreadySent) => ALREADY_SENT.to_owned(),
                Err(e) => store_error(e),
            };
            self.unmark_sent(&marked, chat.id());
            return Err(mark);
        }
        let original = continued_from
            .filter(|id| is_valid_chat_id(id))
            .and_then(|id| self.store.get(id).ok().flatten())
            .map(|c| c.title().to_owned());
        let title = first_message_title(content, &metas, original.as_deref());
        let mut message = Message::user(content, metas);
        // H5: the question names its recipient now, so it has an owner even while its reply is
        // being written, or if that reply is never saved.
        message.set(switch::RECIPIENT, switch::recipient(setup.destination()));
        if quick.is_some_and(|ask| ask.fresh) {
            message.set(switch::QUICK, true);
        }
        let mut problem = None;
        let destination = setup.destination();
        let updated = self.store.update(chat.id(), |c| {
            // M7: the plan is checked again under the store's lock, as it is saved.
            if let Some(plan) = approves_plan
                && let Err(e) = switch::plan_visible(c, plan, destination)
            {
                problem = Some(e);
                return false;
            }
            // D20: a plan written after a plug-in's result keeps the approval gate closed, also
            // when this message is answered again.
            if approves_plan.is_some()
                && let Some(name) = plugins::plan_outside(c)
            {
                message.set(plugins::PLAN_OUTSIDE, name);
            }
            if chat_id.is_none() {
                knowledge::choose(c, &new_choice);
                if let Some(ask) = quick {
                    ask.name_chat(c);
                }
            }
            c.messages_mut().push(message.clone());
            let users = c.messages().iter().filter(|m| m.role() == "user").count();
            if !c.title_set_by_user() && users == 1 {
                c.set_title(&title);
            }
            true
        });
        if let Some(problem) = problem {
            self.unmark_sent(&marked, chat.id());
            return Err(problem);
        }
        let chat = match updated {
            Ok(Some(chat)) => chat,
            // The message was not saved, so its files were not sent: give them back, so a
            // retry doesn't meet "That file was already sent".
            Ok(None) => {
                self.unmark_sent(&marked, chat.id());
                return Err(NOT_FOUND.to_owned());
            }
            Err(e) => {
                self.unmark_sent(&marked, chat.id());
                return Err(store_error(e));
            }
        };
        self.start_turn(
            TurnPlan {
                chat,
                setup,
                guard,
                user_message: Some(message),
                replaced_id: None,
                skills,
                limits,
                permissions_note: None,
            },
            sink,
        )
    }

    /// Replaces one of your messages and answers it again. S6a: any of your messages in the
    /// conversation shown can be edited; the old message and everything after it are kept as a
    /// version (`branches`), never deleted.
    #[cfg(test)]
    pub fn edit(
        self: &Arc<Self>,
        chat_id: &str,
        message_id: &str,
        content: &str,
        model: &str,
        sink: Sink,
    ) -> Result<Value, String> {
        self.edit_resending(
            chat_id,
            message_id,
            content,
            model,
            &switch::Resend::default(),
            sink,
        )
    }

    /// [`Self::edit`] with your answer for the message's files (H6): sending files again to a
    /// computer they were not sent to needs an answer that names this message.
    pub fn edit_resending(
        self: &Arc<Self>,
        chat_id: &str,
        message_id: &str,
        content: &str,
        model: &str,
        resend: &switch::Resend,
        sink: Sink,
    ) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        if !is_valid_message_id(message_id) {
            return Err("Invalid message id".to_owned());
        }
        let (setup, limits) = self.resolve_model(model)?;
        switch::usable(setup.destination())?;
        let setup = self.with_profile(setup, Some(chat_id));
        let skills = self.skills_for(&setup, content, Some(chat_id))?;
        let guard = self.claim(chat_id)?;
        let mut problem: Option<String> = None;
        let mut new_message: Option<Message> = None;
        let chat = self
            .store
            .update(chat_id, |c| {
                if let Some(reason) = c.read_only_reason() {
                    problem = Some(reason);
                    return false;
                }
                let Some(index) = c.messages().iter().position(|m| m.id() == message_id) else {
                    problem = Some(EDIT_GONE.to_owned());
                    return false;
                };
                if c.messages()[index].role() != "user" {
                    problem = Some(ONLY_YOURS.to_owned());
                    return false;
                }
                if let Err(e) = knowledge::check_local(&setup, &knowledge::chosen(c)) {
                    problem = Some(e);
                    return false;
                }
                if let Err(e) = switch::check(c, &c.messages()[..index], setup.destination()) {
                    problem = Some(e);
                    return false;
                }
                // The edited message keeps the files that were attached to it, unless they were
                // for another computer and you chose to leave them out (H6).
                let keep =
                    match switch::resend_files(c.messages(), index, setup.destination(), resend) {
                        Ok(keep) => keep,
                        Err(e) => {
                            problem = Some(e);
                            return false;
                        }
                    };
                let files = if keep {
                    c.messages()[index].attachments().to_vec()
                } else {
                    Vec::new()
                };
                if let Err(e) = check_message(content, !files.is_empty()) {
                    problem = Some(e);
                    return false;
                }
                let mut message = Message::user(content, files.clone());
                message.set(switch::RECIPIENT, switch::recipient(setup.destination()));
                // S18a: an edited quick ask still starts fresh.
                if let Some(quick) = c.messages()[index].get(switch::QUICK).cloned() {
                    message.set(switch::QUICK, quick);
                }
                // D20: it still follows the plan it approved.
                if let Some(name) = c.messages()[index].get(plugins::PLAN_OUTSIDE) {
                    message.set(plugins::PLAN_OUTSIDE, name.clone());
                }
                // The old message and what followed it stay as a version (checked above).
                if let Err(e) = c.fork_at(index) {
                    problem = Some(e);
                    return false;
                }
                c.messages_mut().push(message.clone());
                // An edit that still carries a summary keeps the title the chat has.
                if !c.title_set_by_user() && index == 0 && !is_summary_only(content) {
                    c.set_title(&first_message_title(content, &files, None));
                }
                new_message = Some(message);
                true
            })
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        if let Some(problem) = problem {
            return Err(problem);
        }
        // S15: a new branch starts without what was allowed in the other one.
        let permissions_note = self.leave_branch(&chat, false);
        let setup = self.with_profile(setup, Some(chat_id));
        self.start_turn(
            TurnPlan {
                chat,
                setup,
                guard,
                user_message: new_message,
                replaced_id: Some(message_id.to_owned()),
                skills,
                limits,
                permissions_note,
            },
            sink,
        )
    }

    /// Answers the last user message again. S6a: a trailing reply is kept as a version
    /// (`branches`), never deleted.
    #[cfg(test)]
    pub fn regenerate(
        self: &Arc<Self>,
        chat_id: &str,
        model: &str,
        sink: Sink,
    ) -> Result<Value, String> {
        self.regenerate_resending(chat_id, model, &switch::Resend::default(), sink)
    }

    /// [`Self::regenerate`] with your answer for the question's files (H6).
    #[cfg(test)]
    pub fn regenerate_resending(
        self: &Arc<Self>,
        chat_id: &str,
        model: &str,
        resend: &switch::Resend,
        sink: Sink,
    ) -> Result<Value, String> {
        self.try_again(chat_id, None, model, resend, sink)
    }

    /// Answers a question again. `reply` is the reply to replace, anywhere in the conversation
    /// shown (S15): it and everything after it are kept as a version. Without it, the last
    /// question is answered (again). The question goes as it was, so leaving its files out means
    /// editing it instead (H6).
    pub fn try_again(
        self: &Arc<Self>,
        chat_id: &str,
        reply: Option<&str>,
        model: &str,
        resend: &switch::Resend,
        sink: Sink,
    ) -> Result<Value, String> {
        check_chat_id(chat_id)?;
        if reply.is_some_and(|id| !is_valid_message_id(id)) {
            return Err("Invalid message id".to_owned());
        }
        let (setup, limits) = self.resolve_model(model)?;
        switch::usable(setup.destination())?;
        let setup = self.with_profile(setup, Some(chat_id));
        let existing = self
            .store
            .get(chat_id)
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        let end = reply_index(&existing, reply)?.unwrap_or(existing.messages().len());
        let last_user_text = existing.messages()[..end]
            .iter()
            .rev()
            .find(|m| m.role() == "user")
            .map(|m| m.content().to_owned())
            .unwrap_or_default();
        let skills = self.skills_for(&setup, &last_user_text, Some(chat_id))?;
        let guard = self.claim(chat_id)?;
        let mut problem: Option<String> = None;
        let mut removed_id: Option<String> = None;
        let chat = self
            .store
            .update(chat_id, |c| {
                if c.messages().is_empty() {
                    problem = Some(NOTHING_TO_REGENERATE.to_owned());
                    return false;
                }
                let replaced = match reply_index(c, reply) {
                    Ok(at) => at,
                    Err(e) => {
                        problem = Some(e);
                        return false;
                    }
                };
                if let Err(e) = knowledge::check_local(&setup, &knowledge::chosen(c)) {
                    problem = Some(e);
                    return false;
                }
                // The reply being replaced, and what follows it, are not sent again.
                let kept = replaced.unwrap_or(c.messages().len());
                // H6: the question is sent again, so it goes through the history choice like
                // any earlier message, and "Start fresh" never replays it.
                let sent = &c.messages()[..kept];
                if let Err(e) = switch::check(c, sent, setup.destination())
                    .and_then(|()| switch::fresh_covers_question(c, sent, setup.destination()))
                {
                    problem = Some(e);
                    return false;
                }
                // H6: once you chose to send the question's files to this computer, the
                // question remembers it, so the next Retry there doesn't ask again.
                let mut note_files = false;
                if kept > 0 && sent[kept - 1].role() == "user" {
                    let asked =
                        !switch::foreign_files(sent, kept - 1, setup.destination()).is_empty();
                    match switch::resend_files(sent, kept - 1, setup.destination(), resend) {
                        Ok(true) => note_files = asked,
                        Ok(false) => {
                            problem = Some(
                                "To send this question without its files, edit it instead."
                                    .to_owned(),
                            );
                            return false;
                        }
                        Err(e) => {
                            problem = Some(e);
                            return false;
                        }
                    }
                }
                if let Some(at) = replaced {
                    if let Some(reason) = c.read_only_reason() {
                        problem = Some(reason);
                        return false;
                    }
                    // Checked before the fork, so a refusal leaves the chat as it was.
                    if at == 0 || c.messages()[at - 1].role() != "user" {
                        problem = Some(NOTHING_TO_REGENERATE.to_owned());
                        return false;
                    }
                    removed_id = Some(c.messages()[at].id().to_owned());
                    if let Err(e) = c.fork_at(at) {
                        problem = Some(e);
                        return false;
                    }
                }
                if c.messages().last().map(Message::role) != Some("user") {
                    problem = Some(NOTHING_TO_REGENERATE.to_owned());
                    return false;
                }
                if note_files && let Some(question) = c.messages_mut().last_mut() {
                    switch::note_files_sent(question, setup.destination());
                }
                true
            })
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        if let Some(problem) = problem {
            return Err(problem);
        }
        // S15: a new branch starts without what was allowed in the other one. Answering a
        // question that has no reply yet starts no branch.
        let permissions_note = removed_id
            .is_some()
            .then(|| self.leave_branch(&chat, false))
            .flatten();
        let setup = self.with_profile(setup, Some(chat_id));
        self.start_turn(
            TurnPlan {
                chat,
                setup,
                guard,
                user_message: None,
                replaced_id: removed_id,
                skills,
                limits,
                permissions_note,
            },
            sink,
        )
    }
}

/// "Ask before each lookup" (Developer mode): the wait for Allow or Deny.
mod agent;
mod ask;
/// S15: showing a branch, the branch tree, what a branch may keep, and replay.
mod branching;
mod changes;
mod checks;
/// S5: the pre-send estimate and manual summaries ("Summarise older messages…").
mod compact;
mod evidence;
/// Pin, export, delete all, and a reply's request bodies for "What was sent".
mod extras;
mod from_workflow;
pub use from_workflow::{model_copy as workflow_text, workflow_of};
/// S16: which knowledge collections a chat may search, and the passages for a question.
mod knowledge;
/// H7: the notes a reply uses, and the ones the model proposes.
mod memory;
/// S12b: theme and profile files are named the same way as chat exports.
pub(crate) use extras::export_name;
pub use memory::NoteInput;
mod commands;
mod plugins;
mod request;
pub(crate) use request::graded_thinking;
/// S18a: questions from the quick ask box, saved in one chat a day.
pub(crate) mod quick;
/// M1: a reply's usage over every request it made.
pub(crate) mod round_usage;
/// Review step 1: earlier messages stay off a newly chosen computer until you choose.
pub(crate) mod switch;
#[cfg(test)]
pub(crate) use request::{OWN_HEADING, OWN_LEAD};
pub(crate) mod toolcheck;
mod turn;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod quick_tests;

#[cfg(test)]
mod knowledge_tests;
#[cfg(test)]
mod memory_tests;

#[cfg(test)]
mod s5_tests;

#[cfg(test)]
mod s6a_tests;

#[cfg(test)]
mod switch_tests;

#[cfg(test)]
mod remote_scope_tests;

#[cfg(test)]
mod server_tests;
