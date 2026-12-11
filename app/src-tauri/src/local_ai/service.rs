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
//!   after the owner pressed the labelled button. The name passes `names::pull_name`. The
//!   drive Ollama downloads to (`OLLAMA_MODELS`, else its default) must have room: checked
//!   before it starts when the size is known (the curated list), and again as soon as Ollama
//!   says how big the download is (every pull, so a pasted name is checked too): a download
//!   that won't fit is stopped with the reason. One download at a time; Cancel stops it.
//! - [`LocalAiService::install_ollama`] (S8b): the one-click Ollama install (`install.rs`):
//!   download with Windows' curl, check Ollama's signature, run its visible installer, then
//!   look again.

use super::detect::{self, Env};
use super::install::{Installer, Outcome};
use super::names;
use super::supervisor::{Status, Supervisor};
use crate::applog;
use crate::models::service::{ClaimKind, ModelClaims};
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
    /// Shared with the Models page's delete, so a model is never deleted while it downloads.
    claims: Arc<ModelClaims>,
    pull_config: PullConfig,
    /// S8b: the one-click install; `None` in the self-tests (no button is shown then).
    installer: Option<Installer>,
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
            claims: Arc::default(),
            pull_config: PullConfig::default(),
            installer: None,
        }
    }

    /// The download and delete claims, for the model library (`ModelLibrary::with_claims`).
    pub fn claims(&self) -> Arc<ModelClaims> {
        Arc::clone(&self.claims)
    }

    /// S8b: offers the one-click Ollama install.
    pub fn with_installer(mut self, installer: Installer) -> Self {
        self.installer = Some(installer);
        self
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

    /// The setting "Stop local AI when Observatory closes" (on when unreadable; S9: always on
    /// where the system fixes it, see [`super::FIXED_SWITCHES`]).
    pub fn stop_on_close(&self) -> bool {
        if let Some((_, fixed, _)) = super::FIXED_SWITCHES
            .iter()
            .find(|(key, ..)| *key == "stopOnClose")
        {
            return *fixed;
        }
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
        detect::models_folder_for(&self.env, self.supervisor.started_ours())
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
                "drive": folder.as_ref().and_then(detect::ModelsFolder::drive),
                "freeBytes": free,
            },
            "otherApps": detect::other_apps(&self.env),
            // S8b: the one-click install is offered while Ollama isn't found (never in the
            // self-tests); `installingOllama` while one is under way.
            "canInstallOllama": self.installer.is_some(),
            "installingOllama": self.installer.as_ref().is_some_and(Installer::busy),
            // S9: the page words the manual install, the stop advice and the program check
            // for the system it runs on.
            "platform": crate::diag::bridge::PLATFORM,
        })
    }

    /// Downloads `name` through Ollama. `expected_bytes` (from the curated list, when known)
    /// is checked against the free space first; the size Ollama reports is checked as soon as
    /// it is known, and a download that won't fit is stopped with the reason. `progress` gets
    /// `{status, completed, total}` as it goes. Returns `{outcome: "completed"|"cancelled",
    /// name}`; a failure is an error in plain words.
    pub fn pull(
        &self,
        input: &str,
        expected_bytes: Option<u64>,
        progress: impl FnMut(Value),
    ) -> Result<Value, String> {
        self.pull_with_disk_check(input, expected_bytes, false, progress)
    }

    pub fn pull_with_disk_check(
        &self,
        input: &str,
        expected_bytes: Option<u64>,
        require_disk_check: bool,
        mut progress: impl FnMut(Value),
    ) -> Result<Value, String> {
        let name = names::pull_name(input)?;
        // Free space when the download starts (`None`: unknown, e.g. a network folder).
        let free = self
            .models_folder()
            .and_then(|f| detect::free_bytes(&f.path));
        if require_disk_check {
            if free.is_none() {
                return Err("Could not check free space on the Ollama models drive. Check that Ollama's models folder is on a local drive and try again.".into());
            }
            if expected_bytes.is_none_or(|size| size == 0) {
                return Err("The download size is unknown. Choose another model or tag.".into());
            }
        }
        if let Some(need) = expected_bytes.filter(|n| *n > 0)
            && let Some(reason) = free.and_then(|free| room_for(need, free))
        {
            return Err(reason);
        }
        let mut too_big: Option<String> = None;
        let mut checked_total = 0u64;
        let cancel = CancelToken::new();
        // Held to the end of the download: the model can't be deleted meanwhile.
        let _claim = self.claims.claim(&name, ClaimKind::Download)?;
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
                // Ollama's own size, checked each time it grows (a model can have more parts).
                let (_, total) = tally.bytes();
                if too_big.is_none() && total > checked_total {
                    checked_total = total;
                    if let Some(reason) = free.and_then(|free| room_for(total, free)) {
                        too_big = Some(reason);
                        cancel.cancel();
                    }
                }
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
            PullOutcome::Cancelled => match too_big {
                Some(reason) => (Err(reason), "stopped: no room"),
                None => (
                    Ok(json!({"outcome": "cancelled", "name": name})),
                    "cancelled",
                ),
            },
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

    /// S8b: the one-click Ollama install (see `install.rs`), after the owner pressed the labelled
    /// button. `progress` gets `{phase, received, total}`. Returns `{outcome, exitCode, check}`:
    /// `outcome` is `cancelled`, `installed` (Ollama is found now) or `not-installed` (the
    /// installer closed without installing); `check` is a fresh system check.
    pub fn install_ollama(&self, progress: impl FnMut(Value)) -> Result<Value, String> {
        let Some(installer) = &self.installer else {
            return Err("The one-click install isn't available here. Download Ollama yourself from ollama.com.".to_owned());
        };
        if detect::find_ollama(&self.env).is_some() {
            return Err("Ollama is already installed. Turn on Local AI to start it.".to_owned());
        }
        let outcome = installer.install(progress)?;
        let check = self.check();
        let installed = check["ollama"]["installed"].as_bool() == Some(true);
        Ok(match outcome {
            Outcome::Cancelled => json!({"outcome": "cancelled", "exitCode": null, "check": check}),
            Outcome::Ran(code) => json!({
                "outcome": if installed { "installed" } else { "not-installed" },
                "exitCode": code,
                "check": check,
            }),
        })
    }

    /// S8b: cancels the install's download, if one is running.
    pub fn cancel_install(&self) -> bool {
        self.installer.as_ref().is_some_and(Installer::cancel)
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
