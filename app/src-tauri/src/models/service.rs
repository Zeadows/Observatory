use super::fit::{self, Change, Fit, Verification, VerificationStatus as Check};
use crate::chat::service::{check_model_name, graded_thinking};
use observatory_chats::{SettingsStore, now_iso, write_atomic};
use observatory_ollama::{
    CancelToken, ChatRequestInput, ErrorKind, HistoryMessage, ModelSummary, OllamaClient,
    build_chat_request, filter_options,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const TEST_VERSION: u32 = 1;
const TEST_TIME: Duration = Duration::from_secs(60);
const MAX_STORE: usize = 1024 * 1024;
const MAX_RESULTS: usize = 1024;
const STORE_ERROR: &str = "Could not read the saved model tests. Check the app data folder.";
const REPLY_RUNNING: &str =
    "A chat reply is being written. Wait for it to finish or stop it, then test the model.";

/// Whether a chat or side-chat reply is running now (the test would compete with it).
pub type ReplyCheck = Box<dyn Fn() -> bool + Send + Sync>;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct TestResult {
    tested_at: String,
    tokens_per_second: Option<f64>,
    gpu_bytes: Option<u64>,
    loaded_bytes: Option<u64>,
    /// The context the GPU placement was measured at (Ollama's figure, else the one sent).
    context_tokens: Option<u64>,
    #[serde(default)]
    fit: Option<Value>,
    tool: ToolResult,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ToolResult {
    Passed,
    Failed,
    Unsupported,
    Unavailable,
}

#[derive(Deserialize, Serialize)]
struct TestStore {
    version: u32,
    results: BTreeMap<String, TestResult>,
}

impl TestStore {
    fn empty() -> Self {
        Self {
            version: TEST_VERSION,
            results: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StoreError {
    /// The file could not be opened or read (permissions, a locked file).
    Unreadable,
    /// The file is too large, not valid JSON or another format: kept aside at the next save.
    Damaged,
}

impl StoreError {
    fn message(self) -> String {
        match self {
            Self::Unreadable => STORE_ERROR.into(),
            Self::Damaged => "The saved model tests were damaged. They will be kept aside as model-tests.json.bad and a fresh list started at the next test.".into(),
        }
    }
}

/// What holds the library's one operation slot.
enum Operation {
    Test(CancelToken),
    Delete,
    VerifyFit,
}

#[derive(Default)]
struct FitReadings {
    fingerprint: String,
    limits: BTreeMap<String, u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimKind {
    Download,
    Delete,
}

/// The models with a download or a delete in progress, shared by the download (local_ai) and
/// the library's delete, so neither starts on a model while the other is at work on it.
#[derive(Default)]
pub struct ModelClaims(Mutex<BTreeMap<String, ClaimKind>>);

/// Held while the download or delete runs; dropping it releases the model.
pub struct Claim {
    claims: Arc<ModelClaims>,
    key: String,
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.claims
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.key);
    }
}

impl ModelClaims {
    /// Claims `name` for `kind`, or says in plain words what is already happening to it.
    pub fn claim(self: &Arc<Self>, name: &str, kind: ClaimKind) -> Result<Claim, String> {
        let key = claim_key(name);
        let mut claims = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(running) = claims.get(&key) {
            return Err(match running {
                ClaimKind::Download => format!(
                    "{name} is downloading. Wait for the download to finish or cancel it, then try again."
                ),
                ClaimKind::Delete => {
                    format!("{name} is being deleted. Try again when that finishes.")
                }
            });
        }
        claims.insert(key.clone(), kind);
        Ok(Claim {
            claims: Arc::clone(self),
            key,
        })
    }
}

/// One spelling per model: Ollama's names ignore case, and a name without a tag is `:latest`.
fn claim_key(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    let last = lower.rsplit('/').next().unwrap_or(&lower);
    if last.contains(':') {
        lower
    } else {
        format!("{lower}:latest")
    }
}

pub struct ModelLibrary {
    fit: Option<Fit>,
    game: Option<Arc<crate::game_mode::GameMode>>,
    client: OllamaClient,
    test_file: PathBuf,
    // Delete and test use the same slot, so a model cannot be removed during its test. The
    // lock itself is held only to look at or change the slot, never during a request to Ollama.
    operation: Mutex<Option<Operation>>,
    fit_save: Mutex<()>,
    fit_readings: Mutex<FitReadings>,
    /// Shared with downloads (local_ai), so a model is never deleted while it downloads.
    claims: Arc<ModelClaims>,
    /// The saved per-model options, so the test uses the owner's context for that model.
    settings: Option<Arc<SettingsStore>>,
    replies_running: ReplyCheck,
}

/// The models of the connections besides this PC's Ollama, as rows of the Models page.
#[derive(Default)]
struct Connected {
    rows: Vec<Value>,
    reachable: bool,
    remote_error: Option<String>,
    server_error: Option<String>,
}

impl ModelLibrary {
    pub fn new(client: OllamaClient, test_file: PathBuf) -> Self {
        Self {
            fit: None,
            game: None,
            client,
            test_file,
            operation: Mutex::new(None),
            fit_save: Mutex::new(()),
            fit_readings: Mutex::default(),
            claims: Arc::default(),
            settings: None,
            replies_running: Box::new(|| false),
        }
    }

    /// Shares the download claims (`LocalAiService::claims`).
    pub fn with_claims(mut self, claims: Arc<ModelClaims>) -> Self {
        self.claims = claims;
        self
    }

    pub fn with_game_mode(mut self, game: Arc<crate::game_mode::GameMode>) -> Self {
        self.game = Some(game);
        self
    }

    pub fn with_settings(mut self, settings: Arc<SettingsStore>) -> Self {
        self.settings = Some(settings);
        self
    }

    pub(crate) fn with_fit(mut self, fit: Fit) -> Self {
        self.fit = Some(fit);
        self
    }

    pub(crate) fn fit_on_startup(&self) {
        let Some(fit) = &self.fit else {
            return;
        };
        let Some(settings) = self.settings.as_ref().and_then(|s| s.get().ok()) else {
            return;
        };
        if crate::remote_ollama::Config::read(&settings).is_some_and(|c| !c.includes_local()) {
            return;
        }
        let models = self
            .client
            .clone()
            .with_timeout(Duration::from_secs(4))
            .list_models()
            .ok();
        if let Some(store) = &self.settings {
            fit.startup(models.as_deref(), store);
        }
    }

    fn fit_snapshot(&self, models: Option<&[ModelSummary]>) -> Option<Value> {
        self.fit.as_ref()?.snapshot(models, self.settings.as_ref()?)
    }

    pub(crate) fn remember_fit_limit(&self, name: &str, max: u64) {
        let mut readings = self
            .fit_readings
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(limit) = readings.limits.get_mut(name) {
            *limit = max;
        }
    }

    pub(crate) fn save_fit(&self, change: Change) -> Result<Value, String> {
        const STALE: &str =
            "The PC readings or installed models changed. Refresh Models before applying.";
        let _save = self.fit_save.lock().unwrap_or_else(PoisonError::into_inner);
        change.validate()?;
        let store = self.settings.as_ref().ok_or("Settings are unavailable.")?;
        let client = self.client.clone().with_timeout(Duration::from_secs(4));
        let mut verification = None;
        if let Change::ApplyModel { fingerprint, .. } | Change::ApplyServer { fingerprint } =
            &change
        {
            let settings = store.get().map_err(crate::settings::service::store_error)?;
            if crate::remote_ollama::Config::read(&settings).is_some_and(|c| !c.includes_local()) {
                return Err("This setup uses only the other Ollama computer.".into());
            }
            let models = match client.list_models() {
                Ok(models) => Some(models),
                Err(e)
                    if e.kind == ErrorKind::NotRunning
                        && matches!(change, Change::ApplyModel { .. }) =>
                {
                    None
                }
                Err(e) => return Err(e.message),
            };
            let snapshot = self.fit_snapshot(models.as_deref()).ok_or(STALE)?;
            if let Change::ApplyModel {
                name, context, gpu, ..
            } = &change
            {
                if models
                    .as_ref()
                    .is_some_and(|models| !models.iter().any(|m| m.name == *name))
                {
                    return Err("That local model is no longer installed. Refresh the list.".into());
                }
                let details = models
                    .as_ref()
                    .map(|_| client.model_details(name))
                    .transpose();
                let (max, online) = match details {
                    Ok(Some(details)) => {
                        if snapshot["fingerprint"] != *fingerprint {
                            return Err(STALE.into());
                        }
                        (details.max_context, true)
                    }
                    Err(e) if e.kind != ErrorKind::NotRunning => return Err(e.message),
                    _ => {
                        let readings = self
                            .fit_readings
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        if readings.fingerprint != *fingerprint
                            || fit::differs(
                                Some(fingerprint),
                                snapshot["partialFingerprint"].as_str(),
                            )
                        {
                            return Err(STALE.into());
                        }
                        (
                            readings.limits.get(name).copied().filter(|&max| max > 0),
                            false,
                        )
                    }
                };
                if max.is_none_or(|max| *context > max) {
                    return Err("The suggested context exceeds the model's reported limit, or the limit is unavailable.".into());
                }
                verification = Some(if online {
                    self.verify_fit(name, *context, *gpu, &client)
                } else {
                    Verification {
                        context: *context,
                        status: Check::OllamaUnavailable,
                    }
                });
            } else if snapshot["fingerprint"] != *fingerprint {
                return Err(STALE.into());
            }
        }
        if verification.is_some() {
            change.save_with_verification(store, verification)?;
        } else {
            change.save(store)?;
        }
        Ok(json!(verification))
    }

    fn verify_fit(
        &self,
        name: &str,
        context: u64,
        gpu: bool,
        readings: &OllamaClient,
    ) -> Verification {
        let blocked = || {
            if self
                .game
                .as_ref()
                .is_some_and(|game| game.status().active())
            {
                Some(Check::GameMode)
            } else if (self.replies_running)() {
                Some(Check::Busy)
            } else {
                None
            }
        };
        let skipped = |status| Verification { context, status };
        if let Some(reason) = blocked() {
            return skipped(reason);
        }
        let _inference = match &self.game {
            Some(game) => match game.idle_inference() {
                Some(guard) => Some(guard),
                None => return skipped(Check::Busy),
            },
            None => None,
        };
        {
            let mut slot = self
                .operation
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if slot.is_some() {
                return skipped(Check::Busy);
            }
            *slot = Some(Operation::VerifyFit);
        }
        let load = self.client.clone().with_timeout(Duration::from_secs(45));
        let mut attempted_load = false;
        let result = fit::verify_context(context, gpu, |tokens| {
            if let Some(reason) = blocked() {
                return Err(reason);
            }
            // Clear the previous runner so the next request has to load the smaller window.
            if attempted_load {
                readings.unload_model(name).map_err(|_| Check::NoReading)?;
            }
            attempted_load = true;
            fit::probe_context(&load, readings, name, tokens)
        });
        if attempted_load && !(self.replies_running)() {
            let _ = readings.unload_model(name);
        }
        *self
            .operation
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        result
    }

    /// A test refuses to start while `check` says a chat reply is running.
    pub fn with_reply_check(mut self, check: ReplyCheck) -> Self {
        self.replies_running = check;
        self
    }

    /// The context the owner saved for this model (Settings › Generation), if any. The same
    /// filtered options a chat sends, so an invalid value is never used.
    fn saved_context(&self, name: &str) -> Option<u64> {
        let settings = self.settings.as_ref()?.get().ok()?;
        let overrides = settings
            .model_prefs(name)
            .options
            .iter()
            .map(|(key, value)| (key.to_owned(), value.to_serde_json()))
            .collect();
        filter_options(&overrides)
            .get("num_ctx")
            .and_then(Value::as_f64)
            .filter(|n| *n >= 1.0)
            .map(|n| n as u64)
    }

    /// Whether Ollama has `name` loaded now; `None` when it could not say.
    fn is_loaded(&self, name: &str) -> Option<bool> {
        self.client
            .clone()
            .with_timeout(Duration::from_secs(4))
            .loaded_models()
            .ok()
            .map(|models| models.iter().any(|m| m.name == name))
    }

    fn models(&self) -> Result<Vec<ModelSummary>, observatory_ollama::OllamaError> {
        self.client.list_models()
    }

    fn installed_model(&self, name: &str) -> Result<ModelSummary, String> {
        check_model_name(name)?;
        self.models()
            .map_err(|e| e.message)?
            .into_iter()
            .find(|model| model.name == name)
            .ok_or_else(|| "That local model is no longer installed. Refresh the list.".into())
    }

    fn read_tests(&self) -> Result<TestStore, StoreError> {
        let file = match File::open(&self.test_file) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(TestStore::empty()),
            Err(_) => return Err(StoreError::Unreadable),
        };
        let mut bytes = Vec::new();
        file.take((MAX_STORE + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| StoreError::Unreadable)?;
        if bytes.len() > MAX_STORE {
            return Err(StoreError::Damaged);
        }
        let store: TestStore = serde_json::from_slice(&bytes).map_err(|_| StoreError::Damaged)?;
        if store.version != TEST_VERSION {
            return Err(StoreError::Damaged);
        }
        Ok(store)
    }

    /// `model-tests.json.bad` beside the store: where a damaged store is kept for a look.
    fn bad_file(&self) -> PathBuf {
        let mut bad = self.test_file.clone().into_os_string();
        bad.push(".bad");
        PathBuf::from(bad)
    }

    /// The other connections' models, asked at the same time.
    fn connected(&self, settings: Option<&observatory_chats::Settings>) -> Connected {
        use crate::remote_ollama::{Config, Kind, remote_catalog};
        let mut out = Connected::default();
        let Some((store, settings)) = self.settings.as_ref().zip(settings) else {
            return out;
        };
        let listed = std::thread::scope(|scope| {
            let asked = Kind::ALL.map(|kind| {
                Config::of(kind, settings)
                    .map(|config| scope.spawn(move || remote_catalog(store, &config)))
            });
            asked.map(|handle| {
                handle.map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err("Could not list models.".into()))
                })
            })
        });
        for (kind, listed) in Kind::ALL.into_iter().zip(listed) {
            match listed {
                Some(Ok(models)) => {
                    out.reachable = true;
                    out.rows.extend(models.iter().map(|model| {
                        json!({
                            "name": model.id, "displayName": model.display_name(),
                            "machine": model.machine, "remote": model.remote,
                            "server": model.server, "sizeBytes": model.info.size,
                            "quantization": model.info.quantization,
                        })
                    }));
                }
                Some(Err(err)) => match kind {
                    Kind::Ollama => out.remote_error = Some(err),
                    Kind::Compatible => out.server_error = Some(err),
                },
                None => {}
            }
        }
        out
    }

    pub fn installed(&self) -> Result<Value, String> {
        let settings = self.settings.as_ref().and_then(|store| store.get().ok());
        let config = settings
            .as_ref()
            .and_then(crate::remote_ollama::Config::read);
        let connected = self.connected(settings.as_ref());
        // Without this PC's own models: `local_error` says why, when there is a reason to give.
        let without_local = |connected: Connected, local_error: Option<String>| {
            let mut v = json!({
                "reachable": connected.reachable, "models": connected.rows,
                "remoteError": connected.remote_error, "serverError": connected.server_error,
                "fit": self.fit_snapshot(None),
            });
            if let Some(error) = local_error {
                v["localError"] = json!(error);
                v["localReachable"] = json!(false);
            }
            v
        };
        if config.as_ref().is_some_and(|c| !c.includes_local()) {
            return Ok(without_local(connected, None));
        }
        let models = match self.models() {
            Ok(models) => models,
            Err(e) if e.kind == ErrorKind::NotRunning => {
                // Another connection may answer, so this PC's Ollama being off is said on its own.
                let mut v = without_local(connected, None);
                v["localReachable"] = json!(false);
                return Ok(v);
            }
            Err(e)
                if settings
                    .as_ref()
                    .is_some_and(crate::remote_ollama::any_connection) =>
            {
                return Ok(without_local(connected, Some(e.message)));
            }
            Err(e) => return Err(e.message),
        };
        let tests = self.prune_tests(&models);
        let mut rows: Vec<_> = models
            .iter()
            .map(|model| {
                let test = tests
                    .as_ref()
                    .ok()
                    .and_then(|store| store.results.get(model_key(model)?));
                json!({
                    "name": model.name,
                    "sizeBytes": model.size,
                    "machine": "This computer",
                    "quantization": model.quantization,
                    "test": test,
                })
            })
            .collect();
        rows.extend(connected.rows);
        let snapshot = self
            .fit
            .as_ref()
            .zip(self.settings.as_ref())
            .and_then(|(fit, store)| {
                let loaded = self
                    .client
                    .clone()
                    .with_timeout(Duration::from_secs(4))
                    .loaded_models()
                    .ok();
                fit.snapshot_with_usage(Some(&models), store, loaded.as_deref())
            });
        if let Some(fingerprint) = snapshot
            .as_ref()
            .and_then(|snapshot| snapshot["fingerprint"].as_str())
        {
            let mut readings = self
                .fit_readings
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let previous = fit::fields(&readings.fingerprint);
            let current = fit::fields(fingerprint);
            if previous.as_ref().and_then(|f| f.get("models"))
                != current.as_ref().and_then(|f| f.get("models"))
            {
                readings.limits = models.iter().map(|model| (model.name.clone(), 0)).collect();
            }
            readings.fingerprint = fingerprint.to_owned();
        }
        Ok(json!({
            "reachable": true,
            "localReachable": true,
            "models": rows,
            "remoteError": connected.remote_error,
            "serverError": connected.server_error,
            "testError": tests.err().map(StoreError::message),
            "fit": snapshot,
        }))
    }

    /// The saved tests, without those of models no longer installed (a deleted model, or an
    /// older revision replaced by a new download). Under the operation lock, which a test's
    /// save also holds, so a result being saved is never lost.
    fn prune_tests(&self, models: &[ModelSummary]) -> Result<TestStore, StoreError> {
        let _guard = self
            .operation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut store = self.read_tests()?;
        let installed: BTreeSet<&str> = models.iter().filter_map(model_key).collect();
        let before = store.results.len();
        store
            .results
            .retain(|key, _| installed.contains(key.as_str()));
        if store.results.len() != before {
            // Only tidying: a failed write leaves the old entries, which no row shows.
            let _ = self.write_tests(&store);
        }
        Ok(store)
    }

    fn write_tests(&self, store: &TestStore) -> Result<(), String> {
        let bytes =
            serde_json::to_vec_pretty(store).map_err(|_| "Could not format the model test.")?;
        write_atomic(&self.test_file, &bytes)
            .map_err(|_| "Could not save the model test in the app data folder.".into())
    }

    pub fn delete(&self, name: &str) -> Result<(), String> {
        crate::remote_ollama::server_refusal(name, "This model can't be deleted from here.")?;
        check_model_name(name)?;
        // Held to the end: a download of this model can't start until the delete is done.
        let _claim = self.claims.claim(name, ClaimKind::Delete)?;
        {
            let mut slot = self
                .operation
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            match slot.as_ref() {
                Some(Operation::Test(_)) => {
                    return Err(
                        "A model test is running. Wait for it to finish or cancel it first.".into(),
                    );
                }
                Some(Operation::Delete) => {
                    return Err("A model is being deleted. Wait for it to finish.".into());
                }
                Some(Operation::VerifyFit) => {
                    return Err("A fit check is loading a model. Wait for it to finish.".into());
                }
                None => *slot = Some(Operation::Delete),
            }
        }
        let result = self
            .installed_model(name)
            .and_then(|_| self.client.delete_model(name).map_err(|e| e.message));
        *self
            .operation
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        result
    }

    pub fn cancel_test(&self) -> bool {
        let slot = self
            .operation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match slot.as_ref() {
            Some(Operation::Test(cancel)) => {
                cancel.cancel();
                true
            }
            _ => false,
        }
    }

    pub fn test(
        &self,
        name: &str,
        context: Option<u64>,
        started: impl FnOnce(),
    ) -> Result<Value, String> {
        crate::remote_ollama::server_refusal(name, "This model can't be tested from here.")?;
        if let Some(n) = context {
            super::fit::validate_context(n)?;
        }
        let _inference = self.game.as_ref().map(|game| game.inference());
        if self
            .game
            .as_ref()
            .is_some_and(|game| game.status().active())
        {
            return Err("Game mode is active. Try the model test again when it ends.".to_owned());
        }
        if (self.replies_running)() {
            return Err(REPLY_RUNNING.into());
        }
        let cancel = CancelToken::new();
        {
            let mut slot = self
                .operation
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            match slot.as_ref() {
                Some(Operation::Test(_)) => {
                    return Err("A model test is already running.".into());
                }
                Some(Operation::Delete) => {
                    return Err("A model is being deleted. Test again when it finishes.".into());
                }
                Some(Operation::VerifyFit) => {
                    return Err("A fit check is loading a model. Wait for it to finish.".into());
                }
                None => *slot = Some(Operation::Test(cancel.clone())),
            }
        }
        started();
        // A model the test loaded is unloaded again, so the test leaves memory as it found it.
        // Unknown (Ollama didn't say) leaves it alone, and so does a reply started meanwhile.
        let was_loaded = self.is_loaded(name);
        let result = self.measure(name, context, &cancel);
        if was_loaded == Some(false)
            && !(self.replies_running)()
            && self.is_loaded(name) == Some(true)
        {
            let _ = self
                .client
                .clone()
                .with_timeout(Duration::from_secs(4))
                .unload_model(name);
        }
        let mut slot = self
            .operation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let result = if cancel.is_cancelled() {
            Ok(json!({"outcome": "cancelled"}))
        } else {
            // A finished test is always returned; a save that failed only says so.
            result.map(|(key, result)| {
                let digest = key.is_some();
                let save_error = key.and_then(|key| self.save_test(key, &result).err());
                json!({
                    "outcome": "completed",
                    "result": result,
                    "saved": digest && save_error.is_none(),
                    "noDigest": !digest,
                    "saveError": save_error,
                })
            })
        };
        *slot = None;
        result
    }

    fn save_test(&self, key: String, result: &TestResult) -> Result<(), String> {
        let mut store = match self.read_tests() {
            Ok(store) => store,
            // A damaged or hand-edited store is kept aside (replacing an older one) and a
            // fresh one started, so this result is not lost with it.
            Err(StoreError::Damaged) => {
                let bad = self.bad_file();
                let _ = std::fs::remove_file(&bad);
                std::fs::rename(&self.test_file, &bad).map_err(|_| {
                    "The saved model tests were damaged and could not be moved aside.".to_owned()
                })?;
                TestStore::empty()
            }
            Err(error) => return Err(error.message()),
        };
        store.results.insert(key, result.clone());
        if store.results.len() > MAX_RESULTS
            && let Some(oldest) = store
                .results
                .iter()
                .min_by(|(_, a), (_, b)| a.tested_at.cmp(&b.tested_at))
                .map(|(key, _)| key.clone())
        {
            store.results.remove(&oldest);
        }
        self.write_tests(&store)
    }

    fn measure(
        &self,
        name: &str,
        requested_context: Option<u64>,
        cancel: &CancelToken,
    ) -> Result<(Option<String>, TestResult), String> {
        let deadline = Instant::now() + TEST_TIME;
        let client = self.client.clone().with_timeout(Duration::from_secs(4));
        check_model_name(name)?;
        if cancel.is_cancelled() {
            return Err("Model test cancelled.".into());
        }
        let models = client.list_models().map_err(|e| e.message)?;
        let model = models
            .iter()
            .find(|m| m.name == name)
            .ok_or("That local model is no longer installed. Refresh the list.")?;
        if cancel.is_cancelled() {
            return Err("Model test cancelled.".into());
        }
        let details = client.model_details(name).map_err(|e| e.message)?;
        if let Some(n) = requested_context
            && details.max_context.is_none_or(|max| n > max)
        {
            return Err(
                "The test context exceeds the model's reported limit, or the limit is unavailable."
                    .into(),
            );
        }
        // The owner's context for this model, else none: Ollama then keeps a loaded model as
        // it is instead of reloading it at another size. No keep_alive either, so the owner's
        // own setting for how long a model stays loaded is untouched.
        let context = requested_context.or_else(|| self.saved_context(name));
        // A request at another size makes Ollama reload a model already in memory, and the
        // resize would outlast the test. Refusing is simpler and safer than loading it back.
        if let Some(context) = context {
            let loaded = client.loaded_models().map_err(|e| e.message)?;
            if let Some(entry) = loaded.iter().find(|m| m.name == name)
                && entry.context_length != Some(context)
            {
                let held = entry.context_length.map_or_else(
                    || "a context size Ollama does not report".to_owned(),
                    |n| format!("a {n}-token context"),
                );
                return Err(format!(
                    "{name} is already loaded with {held}, and testing at {context} tokens could resize it. Unload it, then test again."
                ));
            }
        }
        let fit = self.fit_snapshot(Some(&models));
        let mut base = serde_json::Map::new();
        base.insert("temperature".into(), json!(0));
        if let Some(context) = context {
            base.insert("num_ctx".into(), json!(context));
        }
        let request = |prompt: &str, limit: u32, tools| {
            let mut options = base.clone();
            options.insert("num_predict".into(), json!(limit));
            let mut request = build_chat_request(&ChatRequestInput {
                model: name.into(),
                history: vec![HistoryMessage {
                    role: "user".into(),
                    content: prompt.into(),
                    ..Default::default()
                }],
                options,
                supports_thinking: details.thinking,
                tools,
                ..Default::default()
            });
            if details.thinking && graded_thinking(&details) {
                request["think"] = json!("low");
            }
            request
        };
        let (_, speed) = client
            .chat_once(
                request(
                    "Write a numbered list of 30 common garden plants, one per line.",
                    64,
                    vec![],
                ),
                time_left(deadline)?,
                cancel,
            )
            .map_err(|e| e.message)?;
        let loaded = time_left(deadline)
            .ok()
            .filter(|_| !cancel.is_cancelled())
            .and_then(|left| {
                client
                    .clone()
                    .with_timeout(left.min(Duration::from_secs(4)))
                    .loaded_models()
                    .ok()
            })
            .and_then(|models| models.into_iter().find(|m| m.name == name));
        let tool = if details.tools {
            let schema = json!({"type":"function","function":{
                "name":"record_colour",
                "description":"Records a colour in the synthetic model test.",
                "parameters":{"type":"object","properties":{"colour":{"type":"string"}},
                    "required":["colour"],"additionalProperties":false}
            }});
            match time_left(deadline).ok().and_then(|left| {
                client.chat_once(
                    request("Call record_colour with colour set to blue. Use the tool exactly once.", 96, vec![schema]),
                    left, cancel,
                ).ok()
            }) {
                Some((reply, _)) => score_tool(&reply),
                None => ToolResult::Unavailable,
            }
        } else {
            ToolResult::Unsupported
        };
        let reported_context = loaded
            .as_ref()
            .and_then(|m| m.context_length.filter(|n| *n > 0));
        Ok((
            model_key(model).map(str::to_owned),
            TestResult {
                tested_at: now_iso(),
                tokens_per_second: speed.decode_tokens_per_sec,
                gpu_bytes: loaded.as_ref().and_then(|m| m.size_vram),
                loaded_bytes: loaded.as_ref().and_then(|m| m.size.filter(|n| *n > 0)),
                context_tokens: reported_context.or(context),
                fit: fit.map(|s| json!({"fingerprint": s["fingerprint"], "serverRunning": s["serverRunning"], "reportedContext": reported_context, "requestedContext": context})),
                tool,
            },
        ))
    }
}

fn model_key(model: &ModelSummary) -> Option<&str> {
    model.digest.as_deref().filter(|digest| {
        let hash = digest.strip_prefix("sha256:").unwrap_or(digest);
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

fn time_left(deadline: Instant) -> Result<Duration, String> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| "The model test ran out of time. Try again when Ollama is idle.".into())
}

fn score_tool(reply: &Value) -> ToolResult {
    let passed = reply["message"]["tool_calls"]
        .as_array()
        .is_some_and(|calls| {
            calls.len() == 1
                && calls[0]["function"]["name"] == "record_colour"
                && calls[0]["function"]["arguments"] == json!({"colour":"blue"})
        });
    if passed {
        ToolResult::Passed
    } else {
        ToolResult::Failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        paths::AppPaths,
        test_support::{FakeOllama, TempDir, done_line, json_reply},
    };
    use std::sync::{Arc, mpsc};

    const NAME: &str = "sample:7b";
    const DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn prepare(fake: &FakeOllama, dir: &TempDir) -> ModelLibrary {
        std::fs::create_dir_all(&dir.0).unwrap();
        ModelLibrary::new(
            OllamaClient::new(fake.addr).unwrap(),
            AppPaths::under(&dir.0).model_tests,
        )
    }

    fn tags(digest: &str) -> Value {
        json!({"models": [
            {"name": NAME, "digest": digest, "size": 42},
            {"name": "remote:cloud", "size": 1}
        ]})
    }

    #[test]
    fn fit_probe_steps_down_after_spill_and_unloads_the_runner() {
        let dir = TempDir::new();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let requests = Arc::clone(&calls);
        let fake = FakeOllama::start(move |req, socket| {
            let mut requests = requests.lock().unwrap();
            match req.path.as_str() {
                "/api/generate" if req.body["keep_alive"] == 0 => {
                    requests.push(0);
                    json_reply(socket, 200, &json!({}));
                }
                "/api/generate" => {
                    assert_eq!(req.body["model"], NAME);
                    assert_eq!(req.body["stream"], false);
                    assert_eq!(req.body["options"]["num_predict"], 1);
                    requests.push(req.body["options"]["num_ctx"].as_u64().unwrap());
                    json_reply(socket, 200, &json!({"done": true}));
                }
                "/api/ps" => {
                    let context = *requests.last().unwrap();
                    let vram = if context > 36_864 { 300 } else { 400 };
                    json_reply(
                        socket,
                        200,
                        &json!({"models": [
                            {"name":NAME, "size":400, "size_vram":vram, "context_length":context}
                        ]}),
                    );
                }
                _ => panic!("unexpected fake Ollama path: {}", req.path),
            }
        });
        let library = prepare(&fake, &dir);
        let result = library.verify_fit(NAME, 65_536, true, &library.client);
        assert_eq!(
            result,
            Verification {
                context: 36_864,
                status: Check::Fits
            }
        );
        assert_eq!(*calls.lock().unwrap(), [65_536, 0, 49_152, 0, 36_864, 0]);
    }

    #[test]
    fn fit_probe_leaves_the_runner_loaded_when_a_reply_starts() {
        let dir = TempDir::new();
        let busy = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reply = Arc::clone(&busy);
        let fake = FakeOllama::start(move |req, socket| match req.path.as_str() {
            "/api/generate" if req.body["options"]["num_predict"] == 1 => {
                reply.store(true, std::sync::atomic::Ordering::SeqCst);
                json_reply(socket, 200, &json!({"done": true}));
            }
            "/api/ps" => json_reply(
                socket,
                200,
                &json!({"models": [
                    {"name":NAME, "size":400, "size_vram":300, "context_length":16384}
                ]}),
            ),
            _ => panic!("unexpected fake Ollama path: {}", req.path),
        });
        let library = prepare(&fake, &dir).with_reply_check(Box::new(move || {
            busy.load(std::sync::atomic::Ordering::SeqCst)
        }));
        assert_eq!(
            library.verify_fit(NAME, 16_384, true, &library.client),
            Verification {
                context: 16_384,
                status: Check::Spilled
            }
        );
    }

    #[test]
    fn game_mode_skips_the_fit_probe() {
        let dir = TempDir::new();
        let fake = FakeOllama::start(|req, _| panic!("unexpected Ollama request: {}", req.path));
        let game = Arc::new(crate::game_mode::GameMode::default());
        game.set_test_status(crate::game_mode::Status::Active);
        let library = prepare(&fake, &dir).with_game_mode(game);
        assert_eq!(
            library.verify_fit(NAME, 16_384, true, &library.client),
            Verification {
                context: 16_384,
                status: Check::GameMode
            }
        );
        assert!(fake.requests.lock().unwrap().is_empty());
    }

    #[test]
    fn apply_with_ollama_off_saves_the_previously_read_estimate() {
        use crate::local_ai::supervisor::{Launch, Supervisor, Timing};
        use observatory_ollama::{OllamaError, SelfHostedTransport};

        #[derive(Debug)]
        struct Offline;
        impl SelfHostedTransport for Offline {
            fn send(
                &self,
                method: &str,
                path: &str,
                _: Option<&[u8]>,
            ) -> observatory_ollama::Result<Box<dyn Read + Send>> {
                assert_eq!(method, "GET");
                assert!(matches!(path, "/api/version" | "/api/tags"));
                Err(OllamaError::new(ErrorKind::NotRunning, "offline"))
            }
        }

        let dir = TempDir::new();
        let store = Arc::new(SettingsStore::open(&dir.0).unwrap());
        let client = OllamaClient::with_self_hosted_transport(Offline);
        let supervisor = Arc::new(Supervisor::new(
            client.clone(),
            Launch::Disabled("test"),
            Timing::default(),
            Box::new(|_| {}),
        ));
        let library = ModelLibrary::new(client, AppPaths::under(&dir.0).model_tests)
            .with_settings(Arc::clone(&store))
            .with_fit(Fit::new(None, supervisor));
        let fingerprint = r#"{"gpu":"g","models":"m","ollama":"1","preset":"off","ram":"1"}"#;
        *library.fit_readings.lock().unwrap() = FitReadings {
            fingerprint: fingerprint.to_owned(),
            limits: [(NAME.into(), 32_768)].into(),
        };
        let apply = |context| {
            library.save_fit(Change::ApplyModel {
                name: NAME.into(),
                context,
                gaming: None,
                fingerprint: fingerprint.to_owned(),
                gpu: true,
            })
        };
        assert!(apply(65_536).is_err());
        assert_eq!(
            apply(32_768).unwrap(),
            json!({"context": 32768, "status":"ollamaUnavailable"})
        );
        assert_eq!(library.saved_context(NAME), Some(32_768));
    }

    #[test]
    fn quick_test_at_a_suggested_context_does_not_change_the_saved_context() {
        let dir = TempDir::new();
        let fake = FakeOllama::start(|req, socket| match req.path.as_str() {
            "/api/tags" => json_reply(socket, 200, &tags(DIGEST)),
            "/api/show" => json_reply(
                socket,
                200,
                &json!({"model_info": {
                    "general.architecture": "sample", "sample.context_length": 8192
                }}),
            ),
            "/api/ps" => json_reply(
                socket,
                200,
                &json!({"models": [{
                    "name": NAME, "size": 400, "size_vram": 400, "context_length": 4096
                }]}),
            ),
            "/api/chat" => json_reply(socket, 200, &done_line()),
            _ => panic!("unexpected fake Ollama path: {}", req.path),
        });
        let settings = Arc::new(SettingsStore::open(&dir.0).unwrap());
        settings
            .update(|prefs| {
                prefs.per_model_mut().insert(
                    NAME,
                    observatory_chats::JsonValue::from(json!({"options": {"num_ctx": 2048}})),
                );
            })
            .unwrap();
        let library = prepare(&fake, &dir).with_settings(settings);
        assert!(library.test(NAME, Some(16384), || {}).is_err());
        assert!(fake.chat_bodies().is_empty());
        let reply = library.test(NAME, Some(4096), || {}).unwrap();
        assert_eq!(reply["result"]["contextTokens"], 4096);
        assert_eq!(
            fake.chat_bodies()[0]["options"]["num_ctx"].as_f64(),
            Some(4096.0)
        );
        assert_eq!(library.saved_context(NAME), Some(2048));
    }

    #[test]
    fn quick_test_never_resizes_a_model_that_is_already_loaded() {
        // What /api/ps reports for the loaded model, and the size the test would send.
        for (held, asked) in [
            (Some(8192), Some(4096)),
            (None, Some(4096)),
            (Some(8192), None),
        ] {
            let dir = TempDir::new();
            let fake = FakeOllama::start(move |req, socket| match req.path.as_str() {
                "/api/tags" => json_reply(socket, 200, &tags(DIGEST)),
                "/api/show" => json_reply(
                    socket,
                    200,
                    &json!({"model_info": {
                        "general.architecture": "sample", "sample.context_length": 8192
                    }}),
                ),
                "/api/ps" => json_reply(
                    socket,
                    200,
                    &json!({"models": [{"name": NAME, "context_length": held}]}),
                ),
                _ => panic!("unexpected fake Ollama path: {}", req.path),
            });
            std::fs::create_dir_all(&dir.0).unwrap();
            let settings = Arc::new(SettingsStore::open(&dir.0).unwrap());
            settings
                .update(|s| s.set("perModel", json!({ NAME: {"options": {"num_ctx": 2048}} })))
                .unwrap();
            let library = prepare(&fake, &dir).with_settings(settings);
            let refused = library.test(NAME, asked, || {}).unwrap_err();
            assert!(refused.contains("Unload it, then test again"), "{refused}");
            assert!(fake.chat_bodies().is_empty());
            let requests = fake.requests.lock().unwrap();
            assert!(requests.iter().all(|(path, _)| path != "/api/generate"));
        }
    }

    #[test]
    fn quick_test_scores_and_persists_the_installed_revision() {
        let dir = TempDir::new();
        let current_digest = Arc::new(Mutex::new(DIGEST.to_owned()));
        let digest = Arc::clone(&current_digest);
        let fake = FakeOllama::start(move |req, socket| match req.path.as_str() {
            "/api/tags" => json_reply(socket, 200, &tags(&digest.lock().unwrap())),
            "/api/show" => json_reply(
                socket,
                200,
                &json!({
                    "capabilities":["tools","thinking"],
                    "thinking_levels":["low","medium","high"]
                }),
            ),
            "/api/ps" => json_reply(
                socket,
                200,
                &json!({"models":[
                    {"name":NAME,"size":400,"size_vram":300}
                ]}),
            ),
            "/api/chat" => {
                let mut reply = done_line();
                if req.body.get("tools").is_some() {
                    reply["message"] = json!({"tool_calls":[{"function":{
                        "name":"record_colour","arguments":{"colour":"blue"}
                    }}]});
                }
                json_reply(socket, 200, &reply);
            }
            _ => panic!("unexpected fake Ollama path: {}", req.path),
        });
        let library = prepare(&fake, &dir);
        let result = library.test(NAME, None, || {}).unwrap();
        assert_eq!(result["outcome"], "completed");
        assert_eq!(result["saved"], true);
        assert_eq!(result["result"]["tokensPerSecond"], 50.0);
        assert_eq!(result["result"]["gpuBytes"], 300);
        assert_eq!(result["result"]["loadedBytes"], 400);
        assert_eq!(result["result"]["tool"], "passed");
        let bodies = fake.chat_bodies();
        assert_eq!(bodies.len(), 2);
        assert_eq!(bodies[0]["stream"], false);
        assert_eq!(bodies[0]["think"], "low");
        // No settings: no num_ctx (a loaded model is not reloaded) and never a keep_alive.
        assert!(bodies.iter().all(|b| b.get("keep_alive").is_none()));
        assert!(bodies[0]["options"].get("num_ctx").is_none());
        assert_eq!(result["result"]["contextTokens"], serde_json::Value::Null);
        assert_eq!(bodies[1]["tools"][0]["function"]["name"], "record_colour");
        let reloaded = prepare(&fake, &dir);
        assert_eq!(reloaded.read_tests().unwrap().version, 1);
        assert_eq!(
            reloaded.installed().unwrap()["models"][0]["test"],
            result["result"]
        );
        *current_digest.lock().unwrap() = "b".repeat(64);
        assert_eq!(
            reloaded.installed().unwrap()["models"],
            json!([
                {"name": NAME, "machine": "This computer", "sizeBytes": 42, "quantization": null, "test": null}
            ])
        );
    }

    #[test]
    fn quick_test_waits_for_chat_replies_uses_the_saved_context_and_unloads_what_it_loaded() {
        let dir = TempDir::new();
        let loaded = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let state = Arc::clone(&loaded);
        let fake = FakeOllama::start(move |req, socket| {
            use std::sync::atomic::Ordering::SeqCst;
            match req.path.as_str() {
                "/api/tags" => json_reply(socket, 200, &tags(DIGEST)),
                "/api/show" => json_reply(socket, 200, &json!({})),
                "/api/ps" => {
                    let models = if state.load(SeqCst) {
                        json!([{"name":NAME,"size":400,"size_vram":100,"context_length":8192}])
                    } else {
                        json!([])
                    };
                    json_reply(socket, 200, &json!({ "models": models }));
                }
                "/api/chat" => {
                    state.store(true, SeqCst);
                    json_reply(socket, 200, &done_line());
                }
                "/api/generate" => {
                    assert_eq!(req.body, json!({"model":NAME,"keep_alive":0}));
                    state.store(false, SeqCst);
                    json_reply(socket, 200, &json!({"done":true}));
                }
                _ => panic!("unexpected fake Ollama path: {}", req.path),
            }
        });
        std::fs::create_dir_all(&dir.0).unwrap();
        let settings = Arc::new(SettingsStore::open(&dir.0).unwrap());
        settings
            .update(|s| s.set("perModel", json!({ NAME: {"options": {"num_ctx": 8192}} })))
            .unwrap();
        let busy = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let reply = Arc::clone(&busy);
        let library = prepare(&fake, &dir)
            .with_settings(settings)
            .with_reply_check(Box::new(move || {
                reply.load(std::sync::atomic::Ordering::SeqCst)
            }));
        let refused = library.test(NAME, None, || {}).unwrap_err();
        assert!(refused.contains("chat reply is being written"), "{refused}");
        assert!(fake.requests.lock().unwrap().is_empty());

        busy.store(false, std::sync::atomic::Ordering::SeqCst);
        let result = library.test(NAME, None, || {}).unwrap();
        assert_eq!(result["outcome"], "completed");
        assert_eq!(result["result"]["contextTokens"], 8192);
        let bodies = fake.chat_bodies();
        assert_eq!(bodies[0]["options"]["num_ctx"], 8192);
        assert!(bodies[0].get("keep_alive").is_none());
        let unloads = fake
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path == "/api/generate")
            .count();
        assert_eq!(unloads, 1, "the model the test loaded is unloaded again");
        assert!(!loaded.load(std::sync::atomic::Ordering::SeqCst));
    }

    fn quick_fake() -> FakeOllama {
        FakeOllama::start(|req, socket| match req.path.as_str() {
            "/api/tags" => json_reply(socket, 200, &tags(DIGEST)),
            "/api/show" => json_reply(socket, 200, &json!({})),
            "/api/ps" => json_reply(socket, 200, &json!({"models":[{"name":NAME}]})),
            "/api/chat" => json_reply(socket, 200, &done_line()),
            _ => panic!("unexpected fake Ollama path: {}", req.path),
        })
    }

    #[test]
    fn a_damaged_test_store_is_moved_aside_and_the_finished_result_kept() {
        let dir = TempDir::new();
        let fake = quick_fake();
        let library = prepare(&fake, &dir);
        std::fs::write(&library.test_file, b"{ not json").unwrap();
        std::fs::write(library.bad_file(), b"an older bad copy").unwrap();
        let listed = library.installed().unwrap();
        assert!(listed["testError"].as_str().unwrap().contains("damaged"));

        let result = library.test(NAME, None, || {}).unwrap();
        assert_eq!(result["outcome"], "completed");
        assert_eq!(result["saved"], true);
        assert_eq!(
            std::fs::read(library.bad_file()).unwrap(),
            b"{ not json",
            "the damaged file replaces the older .bad copy"
        );
        let store = library.read_tests().unwrap();
        assert_eq!(store.results.len(), 1);
        assert_eq!(library.installed().unwrap()["testError"], Value::Null);
    }

    #[test]
    fn a_failed_save_still_returns_the_finished_test() {
        let dir = TempDir::new();
        let fake = quick_fake();
        let library = prepare(&fake, &dir);
        // A folder where the store should be: it can be neither read nor replaced.
        std::fs::create_dir_all(library.test_file.join("blocked")).unwrap();
        let result = library.test(NAME, None, || {}).unwrap();
        assert_eq!(result["outcome"], "completed");
        assert_eq!(result["saved"], false);
        assert_eq!(result["noDigest"], false);
        assert!(result["saveError"].as_str().is_some_and(|e| !e.is_empty()));
        assert_eq!(result["result"]["tokensPerSecond"], 50.0);
    }

    #[test]
    fn reading_the_installed_list_prunes_tests_of_models_no_longer_installed() {
        let dir = TempDir::new();
        let fake = quick_fake();
        let library = prepare(&fake, &dir);
        let mut store = TestStore::empty();
        let result = TestResult {
            tested_at: "2026-12-11T00:00:00Z".into(),
            tokens_per_second: Some(1.0),
            gpu_bytes: None,
            loaded_bytes: None,
            context_tokens: None,
            fit: None,
            tool: ToolResult::Unsupported,
        };
        store
            .results
            .insert(format!("sha256:{DIGEST}"), result.clone());
        store.results.insert(DIGEST.into(), result.clone());
        store.results.insert("c".repeat(64), result);
        library.write_tests(&store).unwrap();
        let listed = library.installed().unwrap();
        assert!(listed["models"][0]["test"].is_object());
        let kept = library.read_tests().unwrap();
        assert_eq!(kept.results.keys().collect::<Vec<_>>(), [DIGEST]);
    }

    #[test]
    fn cancellation_releases_the_library_and_does_not_save() {
        let dir = TempDir::new();
        let (notify, started) = mpsc::channel();
        let (finish, hold) = mpsc::channel();
        let hold = Mutex::new(hold);
        let fake = FakeOllama::start(move |req, socket| match req.path.as_str() {
            "/api/tags" => json_reply(socket, 200, &tags(DIGEST)),
            "/api/show" => json_reply(socket, 200, &json!({})),
            "/api/chat" => {
                notify.send(()).unwrap();
                let _ = hold.lock().unwrap().recv_timeout(Duration::from_secs(20));
                json_reply(socket, 200, &done_line());
            }
            _ => panic!("unexpected fake Ollama path: {}", req.path),
        });
        let library = Arc::new(prepare(&fake, &dir));
        let measuring = Arc::clone(&library);
        let (send, done) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            send.send(measuring.test(NAME, None, || {})).unwrap();
        });
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(
            library
                .test(NAME, None, || {})
                .unwrap_err()
                .contains("already running")
        );
        assert!(
            library
                .delete(NAME)
                .unwrap_err()
                .contains("test is running")
        );
        assert!(library.cancel_test());
        assert_eq!(
            done.recv_timeout(Duration::from_secs(10)).unwrap().unwrap()["outcome"],
            "cancelled"
        );
        let _ = finish.send(());
        worker.join().unwrap();
        assert!(!library.cancel_test());
        assert!(!library.test_file.exists());
    }

    #[test]
    fn delete_uses_the_installed_model_and_accepts_an_empty_success_body() {
        use std::io::Write;
        let dir = TempDir::new();
        let fake = FakeOllama::start(|req, socket| match req.path.as_str() {
            "/api/tags" => json_reply(socket, 200, &tags(DIGEST)),
            "/api/delete" => {
                assert!(req.head.starts_with("DELETE /api/delete "));
                assert_eq!(req.body, json!({"model":NAME}));
                let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            }
            _ => panic!("unexpected fake Ollama path: {}", req.path),
        });
        let library = prepare(&fake, &dir);
        assert!(library.delete("../sample").is_err());
        assert!(library.delete("remote:cloud").is_err());
        library.delete(NAME).unwrap();
        let calls = fake.requests.lock().unwrap();
        assert_eq!(
            calls
                .iter()
                .filter(|(path, _)| path == "/api/delete")
                .count(),
            1
        );
    }

    #[test]
    fn delete_is_refused_while_that_model_downloads_and_a_download_while_it_is_deleted() {
        let dir = TempDir::new();
        let fake = quick_fake();
        let claims = Arc::new(ModelClaims::default());
        let library = prepare(&fake, &dir).with_claims(Arc::clone(&claims));
        // The pull names the model without its tag; Ollama lists it as `:latest`.
        let download = claims.claim("Other", ClaimKind::Download).unwrap();
        let refused = library.delete("other:latest").unwrap_err();
        assert!(refused.contains("is downloading"), "{refused}");
        // Claims are per model: another tag of the same name is a different model.
        assert!(claims.claim("other:1b", ClaimKind::Download).is_ok());
        drop(download);
        let deleting = claims.claim(NAME, ClaimKind::Delete).unwrap();
        let refused = claims.claim(NAME, ClaimKind::Download).err().unwrap();
        assert!(refused.contains("being deleted"), "{refused}");
        drop(deleting);
        assert!(claims.claim(NAME, ClaimKind::Download).is_ok());
        assert!(
            !fake
                .requests
                .lock()
                .unwrap()
                .iter()
                .any(|(path, _)| path == "/api/delete")
        );
    }

    #[test]
    fn a_slow_delete_does_not_hold_the_lock_but_still_blocks_a_test() {
        let dir = TempDir::new();
        let (notify, started) = mpsc::channel();
        let (finish, hold) = mpsc::channel::<()>();
        let hold = Mutex::new(hold);
        let fake = FakeOllama::start(move |req, socket| match req.path.as_str() {
            "/api/tags" => json_reply(socket, 200, &tags(DIGEST)),
            "/api/delete" => {
                notify.send(()).unwrap();
                let _ = hold.lock().unwrap().recv_timeout(Duration::from_secs(20));
                json_reply(socket, 200, &json!({}));
            }
            _ => panic!("unexpected fake Ollama path: {}", req.path),
        });
        let library = Arc::new(prepare(&fake, &dir));
        let deleting = Arc::clone(&library);
        let worker = std::thread::spawn(move || deleting.delete(NAME));
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        // The slot is taken but its lock is free: these answer at once, not after the delete.
        let asked = Instant::now();
        assert!(!library.cancel_test());
        let refused = library.test(NAME, None, || {}).unwrap_err();
        assert!(refused.contains("being deleted"), "{refused}");
        let again = library.delete(NAME).unwrap_err();
        assert!(again.contains("being deleted"), "{again}");
        assert!(asked.elapsed() < Duration::from_secs(10));
        finish.send(()).unwrap();
        worker.join().unwrap().unwrap();
        assert!(library.operation.lock().unwrap().is_none());
    }

    #[test]
    fn a_tool_name_in_text_or_the_wrong_arguments_do_not_pass() {
        assert_eq!(
            score_tool(&json!({"message":{"content":"record_colour blue"}})),
            ToolResult::Failed
        );
        assert_eq!(
            score_tool(&json!({"message":{"tool_calls":[{"function":{
                "name":"record_colour","arguments":{"colour":"red"}
            }}]}})),
            ToolResult::Failed
        );
    }
}
