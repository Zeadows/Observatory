//! Start-up without silent failures (review 07 G6, report 01 F5).
//!
//! [`start`] opens the data folder, takes the data lock, opens the log and every service. It
//! never panics and never deletes anything. What goes wrong becomes a [`Fault`] in plain words
//! with the path concerned:
//! - a **fatal** fault (the data folder is a file or unreadable, `chats` is a file, another
//!   process holds the data lock, a store cannot open) starts no service; the window shows
//!   only an error page (`js/startup.js`) until the owner closes it;
//! - a **warning** (the log had to move to `%TEMP%\Observatory\logs`, the settings file cannot
//!   be read, `uploads` or `skills` is a file, live measurements could not start) lets the app
//!   run and shows a notice at the top of the window.
//!
//! When the data folder is unusable or held by another process, nothing in it is touched: the
//! log goes to the temporary fallback folder.

use crate::applog::Logger;
use crate::chat::bridge::ChatState;
use crate::data::bridge::DataState;
use crate::data::manifest;
use crate::data::picker::{ChosenFolders, FolderPicker};
use crate::data::safety::{Safety, Stores};
use crate::data::usage::UsageService;
use crate::lifecycle::lock::{DataLock, LockError};
use crate::paths::AppPaths;
use crate::permissions::confirm::Confirmer;
use crate::settings::bridge::SettingsState;
use crate::side_chat::bridge::SideChatState;
use observatory_chats::SettingsStore;
use observatory_ollama::OllamaClient;
use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Something that went wrong at start-up, for the page and the log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Fault {
    /// Stable id: `data_folder`, `in_use`, `chats`, `log`, `settings`, `folder`, `services`,
    /// `telemetry`, `data` (S3: restore, migrations, the data manifest).
    pub kind: &'static str,
    /// What is wrong, in one sentence.
    pub title: String,
    /// What it means for the owner and what to do.
    pub detail: String,
    /// The file or folder concerned.
    pub path: Option<String>,
}

impl Fault {
    fn new(kind: &'static str, title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            kind,
            title: title.into(),
            detail: detail.into(),
            path: None,
        }
    }

    fn at(mut self, path: &Path) -> Self {
        self.path = Some(path.display().to_string());
        self
    }

    /// S3: something the data manifest, a migration or a restore did or could not do.
    pub fn data(title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new("data", title, detail)
    }

    /// Live measurements could not start (the sampler thread was refused).
    pub fn telemetry(e: &io::Error) -> Self {
        Self::new(
            "telemetry",
            "Live measurements could not start",
            format!(
                "The Monitor page will stay empty. Windows said: {}. Restarting Observatory may help.",
                os_text(e)
            ),
        )
    }

    /// Writes the fault as a structured, redacted log line (D19): `app startup fault: kind=…
    /// title=… path=… detail=…`.
    pub fn log_to(&self, logger: &Logger, level: crate::applog::Level) {
        use crate::applog::{Value, path, text};
        let mut fields: Vec<(&str, Value)> =
            vec![("kind", self.kind.into()), ("title", text(&self.title))];
        if let Some(p) = &self.path {
            fields.push(("path", path(Path::new(p))));
        }
        fields.push(("detail", text(&self.detail)));
        logger.event(level, "app", "startup fault", &fields);
    }

    /// One log line (no file contents, only the kind, the sentence and the path).
    pub fn log_line(&self) -> String {
        match &self.path {
            Some(p) => format!(
                "startup fault [{}]: {} ({p}): {}",
                self.kind, self.title, self.detail
            ),
            None => format!(
                "startup fault [{}]: {}: {}",
                self.kind, self.title, self.detail
            ),
        }
    }
}

/// What the page asks for first (`startup_status`): a fatal fault means no service runs.
#[derive(Clone, Debug, Default, Serialize)]
pub struct StartupStatus {
    pub fatal: Option<Fault>,
    pub warnings: Vec<Fault>,
    /// The folder the log is really in (the fallback one when `<data>/logs` could not be used).
    pub log_dir: Option<String>,
    /// S8a: nothing was here before this start (no settings file and no chats), so the page
    /// opens the setup. Worked out before anything writes `settings.json`.
    pub first_run: bool,
    /// S9: `windows`, `linux` or `macos` (`diag::bridge::PLATFORM`), filled in when the page asks.
    pub platform: &'static str,
    /// What commands can reach on this PC (`dev::commands::sandbox::Access`), for the warnings
    /// before one runs. Filled in when the page asks.
    #[serde(rename = "commandAccess")]
    pub command_access: serde_json::Value,
    /// S12b: Shift was held while Observatory started (or it was started with `--safe-mode`):
    /// the page leaves custom CSS and the custom theme off for this session.
    pub safe_mode: bool,
}

/// S8a: a first run has no settings file and no chat files yet. An unreadable chats folder
/// counts as not a first run (something is there).
pub fn is_first_run(paths: &AppPaths) -> bool {
    if fs::symlink_metadata(&paths.settings).is_ok() {
        return false;
    }
    match fs::read_dir(&paths.chats) {
        Ok(entries) => !entries
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".json")),
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

const NOTHING_CHANGED: &str = "Nothing was deleted or changed.";

/// An OS error in plain words. Windows says "Cannot create a file when that file already
/// exists" when a folder is in the way of a file or the other way round.
fn os_text(e: &io::Error) -> String {
    if e.kind() == io::ErrorKind::AlreadyExists {
        "a file is in the way".to_owned()
    } else {
        e.to_string()
    }
}

/// `path` exists but is not a folder.
fn is_non_folder(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| !m.is_dir())
}

/// The data folder exists (created if needed), can be listed, and is locked for this process.
pub fn prepare_data(paths: &AppPaths) -> Result<DataLock, Fault> {
    let data = &paths.data;
    if is_non_folder(data) {
        return Err(Fault::new(
            "data_folder",
            "Observatory’s data folder is a file",
            format!(
                "Observatory keeps its chats and settings in this folder, but a file has that name. Move or rename the file, then start Observatory again. {NOTHING_CHANGED}"
            ),
        )
        .at(data));
    }
    if let Err(e) = fs::create_dir_all(data) {
        return Err(Fault::new(
            "data_folder",
            "Observatory can’t create its data folder",
            format!("Windows said: {}. {NOTHING_CHANGED}", os_text(&e)),
        )
        .at(data));
    }
    if let Err(e) = fs::read_dir(data) {
        return Err(Fault::new(
            "data_folder",
            "Observatory can’t read its data folder",
            format!(
                "Windows said: {}. Check the folder’s permissions, then start Observatory again. {NOTHING_CHANGED}",
                os_text(&e)
            ),
        )
        .at(data));
    }
    DataLock::acquire(&paths.lock_file).map_err(|e| match e {
        LockError::Busy => Fault::new(
            "in_use",
            "Observatory is already using this data folder",
            format!(
                "Another Observatory (perhaps in another Windows session) has this folder open, and two copies writing the same chats would lose changes. Close the other one, then start Observatory again. {NOTHING_CHANGED}"
            ),
        )
        .at(data),
        LockError::Io(e) => Fault::new(
            "data_folder",
            "Observatory can’t lock its data folder",
            format!(
                "It locks this file so that two copies never write the same chats. Windows said: {}. {NOTHING_CHANGED}",
                os_text(&e)
            ),
        )
        .at(&paths.lock_file),
    })
}

/// Files where Observatory's folders should be: `chats` is fatal, the others are warnings.
pub fn check_folders(paths: &AppPaths) -> Result<Vec<Fault>, Fault> {
    let file_in_the_way = |path: &Path, what: &str, effect: &str| {
        Fault::new(
            "folder",
            format!("The {what} folder is a file"),
            format!(
                "{effect} Move or rename the file, then restart Observatory. {NOTHING_CHANGED}"
            ),
        )
        .at(path)
    };
    if is_non_folder(&paths.chats) {
        let mut f = file_in_the_way(
            &paths.chats,
            "chats",
            "Observatory keeps one file per chat in this folder and can’t open your chats.",
        );
        f.kind = "chats";
        return Err(f);
    }
    let mut warnings = Vec::new();
    for (path, what, effect) in [
        (
            &paths.uploads,
            "attached files",
            "Attaching files to messages won’t work until it is a folder.",
        ),
        (
            &paths.skills,
            "skills",
            "Skills won’t load until it is a folder.",
        ),
        (
            &paths.knowledge,
            "knowledge",
            "Knowledge collections won’t work until it is a folder.",
        ),
        (
            &paths.workflows,
            "workflows",
            "Workflows won’t work until it is a folder.",
        ),
        (
            &paths.memory,
            "memory",
            "Saved notes won’t be used or saved until it is a folder.",
        ),
        (
            &paths.exports,
            "exports",
            "Exporting chats won’t work until it is a folder.",
        ),
    ] {
        if is_non_folder(path) {
            warnings.push(file_in_the_way(path, what, effect));
        }
    }
    // Review H10: Undo records and search vectors are listed and deleted from Settings › Data,
    // so each must be an ordinary folder here, not a link to somewhere else.
    for (path, what) in [
        (&paths.checkpoints, "Undo records"),
        (&paths.workspace_embeddings, "search vectors"),
        (&paths.plugins, "plug-ins"),
    ] {
        if let Err(detail) = crate::dev::checkpoints::check_store_dir(path, what) {
            warnings.push(
                Fault::new(
                    "folder",
                    format!("The {what} folder can’t be used safely"),
                    detail,
                )
                .at(path),
            );
        }
    }
    Ok(warnings)
}

/// Whether `settings.json` can be read as a settings object. A missing file is fine (the
/// defaults); anything else that can't be used is a warning, and the file is left alone.
pub fn check_settings(path: &Path) -> Option<Fault> {
    let unreadable = |detail: String| {
        Some(Fault::new("settings", "Your settings file can’t be read", detail).at(path))
    };
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            return unreadable(format!(
                "Windows said: {}. Observatory is using the default settings, and changes can’t be saved. {NOTHING_CHANGED}",
                os_text(&e)
            ));
        }
    };
    if meta.is_dir() {
        return unreadable(format!(
            "A folder has the settings file’s name. Observatory is using the default settings, and changes can’t be saved until the folder is moved. {NOTHING_CHANGED}"
        ));
    }
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            return unreadable(format!(
                "Windows said: {}. Observatory is using the default settings, and changes can’t be saved. {NOTHING_CHANGED}",
                os_text(&e)
            ));
        }
    };
    // A UTF-8 byte-order mark (Windows PowerShell 5.1 and older Notepad write one) is not
    // damage.
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    match serde_json::from_slice::<serde_json::Value>(text) {
        Ok(v) if v.is_object() => None,
        _ => unreadable(format!(
            "It isn’t a settings file Observatory understands (it may be damaged or edited by hand). Observatory is using the default settings for now. {NOTHING_CHANGED}"
        )),
    }
}

/// The log in `<data>/logs`, or in `<fallback>/logs` (with a warning) when that can't be used;
/// the app passes [`crate::paths::fallback_log_base`] (`%TEMP%\Observatory`). `use_data` is false when the
/// data folder must not be touched.
pub fn open_logger(
    paths: &AppPaths,
    use_data: bool,
    fallback: &Path,
) -> Result<(Arc<Logger>, Option<Fault>), Fault> {
    let data_error = if use_data {
        match Logger::open(&paths.data) {
            Ok(logger) => return Ok((logger, None)),
            Err(e) => Some(e),
        }
    } else {
        None
    };
    let base = fallback;
    match Logger::open(base) {
        Ok(logger) => {
            let warning = data_error.map(|e| {
                Fault::new(
                    "log",
                    "The log folder can’t be used",
                    format!(
                        "Windows said: {}. Observatory writes its log to {} for now. {NOTHING_CHANGED}",
                        os_text(&e),
                        logger.dir().display()
                    ),
                )
                .at(&paths.logs)
            });
            Ok((logger, warning))
        }
        Err(e) => Err(Fault::new(
            "log",
            "Observatory can’t write its log anywhere",
            format!(
                "Neither its own log folder nor the temporary one can be written. Windows said: {}. {NOTHING_CHANGED}",
                os_text(&e)
            ),
        )
        .at(base)),
    }
}

/// The services behind the pages, opened over `paths`.
pub struct Services {
    pub chat: ChatState,
    pub settings_state: SettingsState,
    pub side: SideChatState,
    pub data: DataState,
    /// S17: workflows (Labs). It holds no thread and reads nothing until the page asks.
    pub workflows: Arc<crate::workflows::service::WorkflowService>,
    /// S8a: the settings store, for the Local AI service built in `main.rs`.
    pub settings: Arc<SettingsStore>,
}

impl Services {
    pub fn open(
        paths: &AppPaths,
        client: &OllamaClient,
        logger: &Arc<Logger>,
        home: Option<PathBuf>,
        picker: Arc<dyn FolderPicker>,
        confirmer: Arc<dyn Confirmer>,
    ) -> Result<Self, Fault> {
        let failed = |e: String| {
            Fault::new(
                "services",
                "Observatory couldn’t open its data",
                format!("{e}. {NOTHING_CHANGED}"),
            )
            .at(&paths.data)
        };
        let settings =
            Arc::new(SettingsStore::open(&paths.data).map_err(|e| failed(e.to_string()))?);
        let chosen = Arc::new(ChosenFolders::default());
        let chat = ChatState::open(
            paths,
            Arc::clone(&settings),
            client.clone(),
            Arc::clone(logger),
            Arc::clone(&picker),
            Arc::clone(&chosen),
            Arc::clone(&confirmer),
        )
        .map_err(failed)?;
        // S3: one chat store, upload store and trash, shared by chat and backup.
        let service = chat.service();
        let (chats, uploads, trash) = service.shared();
        let (skills, audit) = service.skills_parts();
        // M3: Undo records and search vectors, through the chat service's own stores.
        let (checkpoints, vectors) = service.recovery_stores();
        let recovery = crate::data::recovery::Recovery::new(
            checkpoints,
            vectors,
            Arc::clone(&settings),
            confirmer,
            service.running_turns(),
        );
        let workflows = Arc::new(crate::workflows::service::WorkflowService::new(
            paths.workflows.clone(),
            paths.workflow_reviews.clone(),
            crate::workflows::run::Env {
                settings: Arc::clone(&settings),
                client: client.clone(),
                game: Arc::clone(&service.game),
                knowledge: service.knowledge(),
                chat: Arc::clone(&service),
                stream: observatory_ollama::StreamConfig::default(),
            },
        ));
        workflows.set_picker(Arc::clone(&picker));
        let safety = Arc::new(
            Safety::new(
                paths,
                Stores {
                    chats,
                    uploads,
                    settings: Arc::clone(&settings),
                    skills,
                    audit,
                    trash,
                    knowledge: service.knowledge(),
                    workflows: workflows.store(),
                    memory: service.memory(),
                },
                Arc::clone(&picker),
                Arc::clone(&chosen),
            )
            .with_logger(Arc::clone(logger))
            .with_permissions(service.permissions()),
        );
        // S12b: theme and profile files use the same dialogs and folder rules as exports.
        let settings_state = SettingsState::with_files(
            Arc::clone(&settings),
            client.clone(),
            crate::settings::appearance::Files {
                picker: Arc::clone(&picker),
                chosen: Arc::clone(&chosen),
                data: paths.data.clone(),
                exports: paths.exports.clone(),
                backups: paths.backups.clone(),
            },
        );
        let side = SideChatState::open(
            &paths.data,
            Arc::clone(&settings),
            client.clone(),
            Arc::clone(logger),
        )
        .map_err(failed)?;
        let usage = UsageService::new(paths, logger.dir(), home)
            .with_side(side.service())
            .with_settings(Arc::clone(&settings))
            .with_chosen(chosen);
        Ok(Self {
            chat,
            settings_state,
            side,
            data: DataState::new(usage, safety).with_recovery(recovery),
            workflows,
            settings,
        })
    }
}

/// Everything [`start`] produced.
pub struct Started {
    pub paths: Option<AppPaths>,
    pub logger: Arc<Logger>,
    pub lock: Option<DataLock>,
    pub services: Option<Services>,
    pub status: StartupStatus,
}

/// Opens the data folder, the lock, the log and the services. `data_dir` is the folder Tauri
/// resolved (or the self-test's temporary one), or why it could not; `fallback` is where the
/// log goes when the data folder can't take it ([`crate::paths::fallback_log_base`] in the app). Never
/// panics; the only error is not being able to write a log anywhere at all.
pub fn start(
    data_dir: Result<PathBuf, String>,
    client: &OllamaClient,
    home: Option<PathBuf>,
    fallback: &Path,
    picker: Arc<dyn FolderPicker>,
    confirmer: Arc<dyn Confirmer>,
) -> Result<Started, Fault> {
    let mut status = StartupStatus::default();
    let paths = match data_dir {
        Ok(dir) => AppPaths::under(dir),
        Err(e) => {
            let (logger, _) = open_logger(&AppPaths::under(fallback), false, fallback)?;
            status.fatal = Some(Fault::new(
                "data_folder",
                "Observatory can’t find its data folder",
                format!("Windows did not say where the app’s data belongs: {e}. {NOTHING_CHANGED}"),
            ));
            status.log_dir = Some(logger.dir().display().to_string());
            return Ok(Started {
                paths: None,
                logger,
                lock: None,
                services: None,
                status,
            });
        }
    };
    let lock = match prepare_data(&paths) {
        Ok(lock) => lock,
        Err(fault) => {
            let (logger, _) = open_logger(&paths, false, fallback)?;
            status.fatal = Some(fault);
            status.log_dir = Some(logger.dir().display().to_string());
            return Ok(Started {
                paths: Some(paths),
                logger,
                lock: None,
                services: None,
                status,
            });
        }
    };
    let (logger, log_warning) = open_logger(&paths, true, fallback)?;
    status.log_dir = Some(logger.dir().display().to_string());
    status.warnings.extend(log_warning);
    // S3: a restore staged last time is applied (or one cut off is rolled back) first, then the
    // data manifest is checked and any migration runs, all before a store opens.
    for n in crate::data::restore::apply_at_start(&paths)
        .into_iter()
        .chain(manifest::prepare(
            &paths,
            &manifest::known(),
            manifest::MIGRATIONS,
        ))
    {
        // Logged with the other warnings once the app has started (main.rs).
        status.warnings.push(Fault::data(n.title, n.detail));
    }
    match check_folders(&paths) {
        Ok(warnings) => status.warnings.extend(warnings),
        Err(fatal) => status.fatal = Some(fatal),
    }
    status.warnings.extend(check_settings(&paths.settings));
    if status.fatal.is_none()
        && let Ok(store) = SettingsStore::open(&paths.data)
        && let Err(error) = crate::remote_ollama::forget_disconnected(&store)
    {
        status
            .warnings
            .push(Fault::data("Ollama approvals could not be cleared", error));
    }
    // H9: a change or command from another computer that never finished (a crash) may have
    // written after trust was given again; end that trust now.
    if status.fatal.is_none()
        && let Ok(store) = SettingsStore::open(&paths.data)
        && let Err(error) = crate::permissions::mode::recheck_store_at_launch(&store)
    {
        status
            .warnings
            .push(Fault::data("Project trust could not be checked", error));
    }
    status.first_run = status.fatal.is_none() && is_first_run(&paths);
    let services = if status.fatal.is_none() {
        match Services::open(&paths, client, &logger, home, picker, confirmer) {
            Ok(s) => Some(s),
            Err(fault) => {
                status.fatal = Some(fault);
                None
            }
        }
    } else {
        None
    };
    Ok(Started {
        paths: Some(paths),
        logger,
        lock: Some(lock),
        services,
        status,
    })
}

#[cfg(test)]
#[path = "startup_tests.rs"]
mod tests;
