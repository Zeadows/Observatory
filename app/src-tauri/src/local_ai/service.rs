//! S8a: the Local AI control, the setup's system check and model downloads, behind the
//! commands in `bridge.rs`.
//!
//! - [`LocalAiService::status`], [`LocalAiService::start`], [`LocalAiService::stop`]: the
//!   On/Off control (`supervisor.rs`).
//! - [`LocalAiService::check`]: what the setup's system check shows beside the memory and
//!   graphics card figures the page already has from telemetry: Ollama installed (and where),
//!   running (and its version), the models folder and its drive's free space, and other local
//!   AI apps.
//! - [`LocalAiService::pull`]: a download by Ollama itself (`/api/pull` on loopback), only
//!   after the owner pressed the labelled button. The name passes `names::pull_name`; the
//!   models folder's drive must have room for it first. One download at a time; Cancel stops it.

use super::detect::{self, Env};
use super::names;
use super::supervisor::{Status, Supervisor};
use crate::applog;
use crate::paths::MODELS_FOLDER_KEY;
use observatory_chats::SettingsStore;
use observatory_ollama::{CancelToken, OllamaClient, PullConfig, PullOutcome, PullTally};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Room kept free beyond a model's size: Ollama unpacks next to what it downloads, and a full
/// drive breaks more than the download.
pub const DISK_MARGIN_BYTES: u64 = 1024 * 1024 * 1024;

/// How often a download's progress reaches the page (a status change is sent at once).
const PROGRESS_EVERY: Duration = Duration::from_millis(200);

pub struct LocalAiService {
    supervisor: Arc<Supervisor>,
    client: OllamaClient,
    settings: Arc<SettingsStore>,
    env: Env,
    pull: Mutex<Option<(String, CancelToken)>>,
    pull_config: PullConfig,
}

/// Plain words for a byte count, as the page writes them (1 decimal, GB/MB).
pub fn gb(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{:.0} MB", bytes as f64 / 1e6)
    }
}

/// Whether a download of `need` bytes fits in `free`, keeping [`DISK_MARGIN_BYTES`]. `None`
/// when it fits; otherwise the reason in plain words.
pub fn room_for(need: u64, free: u64) -> Option<String> {
    let want = need.saturating_add(DISK_MARGIN_BYTES);
    (free < want).then(|| {
        format!(
            "There isn't enough free space for this model: it needs about {} (plus 1 GB to spare) and the drive holding Ollama's models has {} free. Free some space or pick a smaller model.",
            gb(need),
            gb(free)
        )
    })
}

impl LocalAiService {
    pub fn new(
        supervisor: Arc<Supervisor>,
        client: OllamaClient,
        settings: Arc<SettingsStore>,
        env: Env,
    ) -> Self {
        Self {
            supervisor,
            client,
            settings,
            env,
            pull: Mutex::new(None),
            pull_config: PullConfig::default(),
        }
    }

    #[cfg(test)]
    pub fn with_pull_config(mut self, config: PullConfig) -> Self {
        self.pull_config = config;
        self
    }

    pub fn supervisor(&self) -> &Arc<Supervisor> {
        &self.supervisor
    }

    pub fn status(&self) -> Status {
        self.supervisor.status()
    }

    pub fn start(&self) -> Status {
        self.supervisor.start()
    }

    pub fn stop(&self) -> Status {
        self.supervisor.stop()
    }

    /// The setting "Stop local AI when Observatory closes" (on when unreadable).
    pub fn stop_on_close(&self) -> bool {
        self.settings
            .get()
            .map_or(true, |s| s.local_ai_flag("stopOnClose"))
    }

    /// The setting "Start local AI when Observatory opens" (off when unreadable).
    pub fn start_on_open(&self) -> bool {
        self.settings
            .get()
            .is_ok_and(|s| s.local_ai_flag("startOnOpen"))
    }

    fn models_folder(&self) -> Option<detect::ModelsFolder> {
        let setting = self
            .settings
            .get()
            .ok()
            .map(|s| crate::settings::service::folder_setting(&s, MODELS_FOLDER_KEY))
            .unwrap_or_default();
        detect::models_folder(&setting, &self.env)
    }

    /// The system check (the Ollama, disk and other-apps rows).
    pub fn check(&self) -> Value {
        let found = detect::find_ollama(&self.env);
        let status = self.supervisor.status();
        let folder = self.models_folder();
        let free = folder.as_ref().and_then(|f| detect::free_bytes(&f.path));
        json!({
            "ollama": {
                "installed": found.is_some() || status.state == "on",
                "path": found.as_ref().map(|f| f.exe.display().to_string()),
                "foundBy": found.as_ref().map(|f| f.by.id()),
                "running": status.state == "on",
                "version": status.version,
                "owner": status.owner,
            },
            "models": {
                "folder": folder.as_ref().map(|f| f.path.display().to_string()),
                "source": folder.as_ref().map(|f| f.source),
                "freeBytes": free,
            },
            "otherApps": detect::other_apps(&self.env),
            // S8b: a one-click Ollama install will set this when it exists; the page shows no
            // install button while it is false.
            "canInstallOllama": false,
        })
    }

    /// Downloads `name` through Ollama. `expected_bytes` (from the curated list, when known)
    /// is checked against the free space first. `progress` gets
    /// `{status, completed, total}` as it goes. Returns `{outcome: "completed"|"cancelled",
    /// name}`; a failure is an error in plain words.
    pub fn pull(
        &self,
        input: &str,
        expected_bytes: Option<u64>,
        mut progress: impl FnMut(Value),
    ) -> Result<Value, String> {
        let name = names::pull_name(input)?;
        if let Some(need) = expected_bytes.filter(|n| *n > 0) {
            let free = self
                .models_folder()
                .and_then(|f| detect::free_bytes(&f.path));
            if let Some(reason) = free.and_then(|free| room_for(need, free)) {
                return Err(reason);
            }
        }
        let cancel = CancelToken::new();
        {
            let mut slot = self.pull.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((running, _)) = slot.as_ref() {
                return Err(format!(
                    "{running} is still downloading. Wait for it to finish or cancel it first."
                ));
            }
            *slot = Some((name.clone(), cancel.clone()));
        }
        applog::event(
            applog::Level::Info,
            "local-ai",
            "pull started",
            &[("model", name.as_str().into())],
        );
        let mut tally = PullTally::default();
        let mut last_sent: Option<Instant> = None;
        let mut last_status = String::new();
        let outcome = self
            .client
            .pull_model(&name, &cancel, &self.pull_config, |p| {
                tally.add(p);
                let changed = p.status != last_status;
                if changed || last_sent.is_none_or(|t| t.elapsed() >= PROGRESS_EVERY) {
                    let (completed, total) = tally.bytes();
                    progress(json!({
                        "status": p.status,
                        "completed": completed,
                        "total": total,
                    }));
                    last_sent = Some(Instant::now());
                    last_status.clone_from(&p.status);
                }
            });
        *self.pull.lock().unwrap_or_else(PoisonError::into_inner) = None;
        let (result, word) = match outcome {
            PullOutcome::Completed => (
                Ok(json!({"outcome": "completed", "name": name})),
                "completed",
            ),
            PullOutcome::Cancelled => (
                Ok(json!({"outcome": "cancelled", "name": name})),
                "cancelled",
            ),
            PullOutcome::Failed(e) => (Err(e.to_string()), "failed"),
        };
        applog::event(
            applog::Level::Info,
            "local-ai",
            "pull ended",
            &[("model", name.as_str().into()), ("outcome", word.into())],
        );
        result
    }

    /// Cancels the running download, if any. Returns whether one was running.
    pub fn cancel_pull(&self) -> bool {
        let slot = self.pull.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.as_ref() {
            Some((_, token)) => {
                token.cancel();
                true
            }
            None => false,
        }
    }
}
