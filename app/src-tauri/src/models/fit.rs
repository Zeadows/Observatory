//! A read-only snapshot for the Models page and the explicitly accepted fit settings.
use crate::local_ai::supervisor::{PC_FIT_CACHE_TYPE, Supervisor};
use observatory_chats::{JsonValue, Settings, SettingsStore, write_atomic};
use observatory_core::{
    gpu::{GPU_SOURCE, GpuReader, GpuState},
    telemetry::{MEMORY_SOURCE, SnapshotReader},
};
use observatory_ollama::{LoadedModel, ModelSummary, OllamaClient};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

const PC: &str = "pcFitServer";
/// Beside `settings.json`, like `remote-ollama-approval.json`: not part of the data a backup
/// holds or a restore replaces, so the server preset is only ever switched on by Apply here.
const APPROVAL: &str = "pc-fit-approval.json";
/// The longest stored fingerprint that is read.
const MAX_FINGERPRINT: usize = 2048;
/// Fingerprint fields that describe the cache preset rather than the PC or its models.
const CACHE_FIELDS: [&str; 2] = ["preset", "cache"];
pub(crate) const MODEL: &str = "pcFit";
const CONTEXT: &str = "num_ctx";

pub(crate) struct Fit {
    readings: Option<(SnapshotReader, GpuReader)>,
    supervisor: Arc<Supervisor>,
    processor: OnceLock<Option<String>>,
    changed_at_startup: AtomicBool,
}

impl Fit {
    pub(crate) fn new(
        readings: Option<(SnapshotReader, GpuReader)>,
        supervisor: Arc<Supervisor>,
    ) -> Self {
        Self {
            readings,
            supervisor,
            processor: OnceLock::new(),
            changed_at_startup: AtomicBool::new(false),
        }
    }

    pub(crate) fn startup(&self, models: Option<&[ModelSummary]>, store: &SettingsStore) {
        if let Some(snapshot) = self.snapshot(models, store) {
            self.changed_at_startup
                .store(snapshot["changed"] == true, Ordering::Relaxed);
        }
    }

    pub(crate) fn snapshot(
        &self,
        models: Option<&[ModelSummary]>,
        store: &SettingsStore,
    ) -> Option<Value> {
        self.snapshot_with_usage(models, store, None)
    }

    pub(crate) fn snapshot_with_usage(
        &self,
        models: Option<&[ModelSummary]>,
        store: &SettingsStore,
        loaded: Option<&[LoadedModel]>,
    ) -> Option<Value> {
        let settings = &store.get().ok()?;
        let local = crate::remote_ollama::Config::read(settings).is_none_or(|c| c.includes_local());
        let status = local.then(|| self.supervisor.status());
        let version = status.as_ref().and_then(|s| s.version.as_deref());
        let processor = self.processor.get_or_init(|| {
            let system = sysinfo::System::new_with_specifics(
                sysinfo::RefreshKind::nothing().with_cpu(sysinfo::CpuRefreshKind::nothing()),
            );
            system
                .cpus()
                .first()
                .map(|cpu| cpu.brand().trim().to_owned())
                .filter(|brand| !brand.is_empty())
        });
        let (ram, available, gpu) =
            self.readings
                .as_ref()
                .map_or((None, None, Value::Null), |(sampler, reader)| {
                    let now = Instant::now();
                    let sample = sampler.snapshot();
                    let ram = sample
                        .sampled_at
                        .filter(|at| now.saturating_duration_since(*at) < Duration::from_secs(5))
                        .and(sample.memory_total_bytes);
                    let available = ram
                        .zip(sample.memory_used_bytes)
                        .map(|(total, used)| total.saturating_sub(used));
                    let info = reader.info();
                    let reading = reader.latest(now);
                    let vram = reading
                        .and_then(|gpu| gpu.memory_total_bytes)
                        .filter(|n| *n > 0);
                    let used = reading.and_then(|gpu| gpu.memory_used_bytes);
                    // /api/ps reports VRAM across all cards. Monitor reads only the first card.
                    let ollama_bytes = loaded.filter(|_| info.count == 1).map(|models| {
                        models
                            .iter()
                            .filter_map(|model| model.size_vram)
                            .fold(0u64, u64::saturating_add)
                    });
                    let state = match info.state {
                        _ if vram.is_some() => "ok",
                        GpuState::Unavailable(_) if info.absent => "absent",
                        _ => "unavailable",
                    };
                    (
                        ram,
                        available,
                        json!({"name": info.name, "count": info.count, "bytes": vram,
                "used": used, "ollamaBytes": ollama_bytes, "state": state, "source": GPU_SOURCE}),
                    )
                });
        let hardware =
            json!({"processor": processor, "ramBytes": ram, "ramAvailable": available, "gpu": gpu});
        let server = approved_server(store, settings);
        let cache_type = status.as_ref().and_then(|s| s.cache_type);
        let running = cache_type.is_some();
        // Only what could be read goes in: a missing reading is never compared.
        let reading = with_cache(
            fingerprint(&hardware, version, models),
            server.is_some(),
            status.as_ref().filter(|s| s.state == "on").map(|_| running),
        );
        let fingerprint = Some(reading.as_str()).filter(|f| valid_fingerprint(f));
        let rows: serde_json::Map<String, Value> = settings.per_model().iter().filter_map(|(name, prefs)| {
            let entry = prefs.as_object()?.get(MODEL)?.as_object()?;
            Some((name.to_owned(), json!({
                "context": entry.get("context").and_then(context_value),
                "gaming": entry.get("gaming").and_then(context_value),
                "requested": entry.get("requested").and_then(context_value),
                "requestedGaming": entry.get("requestedGaming").and_then(context_value),
                "verification": entry.get("verification"),
                "active": entry.get("context").and_then(context_value).is_some_and(|n| {
                    settings.model_prefs(name).options.get(CONTEXT).and_then(context_value) == Some(n)
                }),
                "changed": differs(entry.get("fingerprint").and_then(JsonValue::as_str), Some(&reading)),
            })))
        }).collect();
        // The preset is what the server fit applies, so it does not count against itself.
        let server_changed = differs(
            server.as_deref().map(without_cache).as_deref(),
            Some(&without_cache(&reading)),
        );
        let changed = server_changed || rows.values().any(|row| row["changed"] == true);
        Some(json!({
            "hardware": hardware, "ramSource": MEMORY_SOURCE,
            "version": version, "owner": status.as_ref().and_then(|s| s.owner),
            "serverApplied": server.is_some(), "serverChanged": server_changed,
            "serverUnapproved": server.is_none() && settings.get(PC).and_then(JsonValue::as_str).is_some(),
            "serverRunning": running, "cacheType": cache_type, "remoteOnly": !local, "inventory": models.is_some(),
            "gameEnabled": crate::game_mode::enabled(settings, crate::game_mode::ENABLED),
            "rows": rows, "fingerprint": fingerprint, "changed": changed,
            "partialFingerprint": reading,
            "changedAtStartup": fingerprint.is_none() && self.changed_at_startup.load(Ordering::Relaxed),
        }))
    }
}

/// A fingerprint's fields. `None` for text that is not one.
pub(super) fn fields(fingerprint: &str) -> Option<BTreeMap<String, String>> {
    (fingerprint.len() <= MAX_FINGERPRINT)
        .then(|| serde_json::from_str(fingerprint).ok())
        .flatten()
}

fn text(fields: &BTreeMap<String, String>) -> String {
    serde_json::to_string(fields).expect("strings always serialise")
}

/// Whether a field both fingerprints could read differs. A saved value that cannot be read
/// at all differs from anything.
pub(super) fn differs(saved: Option<&str>, current: Option<&str>) -> bool {
    let Some((saved, current)) = saved.zip(current) else {
        return false;
    };
    let Some((saved, current)) = fields(saved).zip(fields(current)) else {
        return true;
    };
    saved
        .iter()
        .any(|(key, value)| current.get(key).is_some_and(|now| now != value))
}

fn hash(value: &Value) -> String {
    Sha256::digest(value.to_string())
        .iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The readings a fit depends on, one hashed field each, leaving out what could not be read.
/// A graphics card that is confirmed absent is a reading; one that did not answer is not.
fn fingerprint(hardware: &Value, version: Option<&str>, models: Option<&[ModelSummary]>) -> String {
    let mut out = BTreeMap::new();
    let mut add = |key: &str, value: String| out.insert(key.to_owned(), value);
    if let Some(processor) = hardware["processor"].as_str() {
        add("cpu", hash(&json!(processor)));
    }
    if let Some(ram) = hardware["ramBytes"].as_u64() {
        add("ram", ram.to_string());
    }
    let gpu = &hardware["gpu"];
    if gpu["state"] == "absent" {
        add("gpu", "absent".into());
    } else if gpu["bytes"].as_u64().is_some() {
        add(
            "gpu",
            hash(&json!([gpu["name"], gpu["count"], gpu["bytes"]])),
        );
    }
    if let Some(version) = version {
        add("ollama", version.to_owned());
    }
    if let Some(models) = models {
        let mut entries: Vec<_> = models
            .iter()
            .map(|model| (&model.name, &model.digest, model.size, &model.modified_at))
            .collect();
        entries.sort_unstable();
        add("models", hash(&json!(entries)));
    }
    text(&out)
}

/// Records what a fit assumed about the context cache: whether the preset is accepted on this
/// PC, and whether the running server asked for Q8_0 (`None` while no server answers).
fn with_cache(fingerprint: String, preset: bool, running: Option<bool>) -> String {
    let mut out = fields(&fingerprint).unwrap_or_default();
    out.insert("preset".into(), if preset { "on" } else { "off" }.into());
    if let Some(running) = running {
        out.insert(
            "cache".into(),
            if running { PC_FIT_CACHE_TYPE } else { "f16" }.into(),
        );
    }
    text(&out)
}

fn without_cache(fingerprint: &str) -> String {
    let Some(mut out) = fields(fingerprint) else {
        return fingerprint.to_owned();
    };
    out.retain(|key, _| !CACHE_FIELDS.contains(&key.as_str()));
    text(&out)
}

fn approval_file(store: &SettingsStore) -> PathBuf {
    store.file().with_file_name(APPROVAL)
}

/// The server fit in the settings, if Apply on this PC is what put it there. A restored
/// backup or a hand edit changes only the settings, so it does not count.
fn approved_server(store: &SettingsStore, settings: &Settings) -> Option<String> {
    let saved = settings.get(PC).and_then(JsonValue::as_str)?;
    let mut bytes = Vec::new();
    std::fs::File::open(approval_file(store))
        .ok()?
        .take(2 * MAX_FINGERPRINT as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    let approval: Value = serde_json::from_slice(&bytes).ok()?;
    (approval["fingerprint"] == saved && valid_fingerprint(saved)).then(|| saved.to_owned())
}

pub(crate) fn pc_enabled(store: &SettingsStore) -> bool {
    store
        .get()
        .is_ok_and(|settings| approved_server(store, &settings).is_some())
}

/// Complete enough to apply a suggestion: memory, graphics card, Ollama and the model list.
fn valid_fingerprint(fingerprint: &str) -> bool {
    fields(fingerprint).is_some_and(|f| {
        ["ram", "gpu", "ollama", "models"]
            .iter()
            .all(|key| f.contains_key(*key))
    })
}

pub(crate) fn validate_context(n: u64) -> Result<(), String> {
    let (_, min, max, _) = observatory_ollama::OPTION_LIMITS
        .iter()
        .find(|(key, ..)| *key == CONTEXT)
        .expect("num_ctx option");
    if (*min as u64..=*max as u64).contains(&n) {
        Ok(())
    } else {
        Err("The suggested context is outside the supported range.".into())
    }
}

fn context_value(value: &JsonValue) -> Option<u64> {
    let n = value.as_f64().filter(|n| n.fract() == 0.0)? as u64;
    validate_context(n).ok().map(|()| n)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum VerificationStatus {
    Fits,
    Spilled,
    GameMode,
    Busy,
    OllamaUnavailable,
    NoReading,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(super) struct Verification {
    pub context: u64,
    pub status: VerificationStatus,
}

pub(super) fn verify_context(
    requested: u64,
    gpu: bool,
    mut probe: impl FnMut(u64) -> Result<bool, VerificationStatus>,
) -> Verification {
    let mut context = requested;
    let mut spilled = None;
    for _ in 0..4 {
        match probe(context) {
            Ok(true) => {
                return Verification {
                    context,
                    status: VerificationStatus::Fits,
                };
            }
            Ok(false) => spilled = Some(context),
            Err(status) if spilled.is_none() => {
                return Verification {
                    context: requested,
                    status,
                };
            }
            Err(_) => break,
        }
        // Drop by at least 25%, rounded down to 4 Ki tokens. For short contexts use
        // 512-token steps so the next probe doesn't drop all the way to the minimum.
        let step = if context >= 8192 { 4096 } else { 512 };
        let next = (context * 3 / 4 / step * step).max(512);
        if !gpu || next >= context {
            break;
        }
        context = next;
    }
    Verification {
        context: spilled.unwrap_or(requested),
        status: VerificationStatus::Spilled,
    }
}

pub(super) fn probe_context(
    load: &OllamaClient,
    readings: &OllamaClient,
    name: &str,
    context: u64,
) -> Result<bool, VerificationStatus> {
    let unavailable = |err: observatory_ollama::OllamaError| {
        if err.kind == observatory_ollama::ErrorKind::NotRunning {
            VerificationStatus::OllamaUnavailable
        } else {
            VerificationStatus::NoReading
        }
    };
    load.probe_model_context(name, context)
        .map_err(unavailable)?;
    let model = readings
        .loaded_models()
        .map_err(unavailable)?
        .into_iter()
        .find(|model| model.name == name && model.context_length == Some(context))
        .ok_or(VerificationStatus::NoReading)?;
    let (size, vram) = model
        .size
        .filter(|&n| n > 0)
        .zip(model.size_vram)
        .ok_or(VerificationStatus::NoReading)?;
    if vram > size {
        return Err(VerificationStatus::NoReading);
    }
    Ok(vram == size)
}

pub(crate) fn gaming_context(settings: &Settings, name: &str) -> Option<u64> {
    let prefs = settings.per_model().get(name)?.as_object()?;
    let fit = prefs.get(MODEL)?.as_object()?;
    let ordinary = prefs
        .get("options")?
        .as_object()?
        .get(CONTEXT)
        .and_then(context_value)?;
    let applied = fit.get("context").and_then(context_value)?;
    let gaming = fit.get("gaming").and_then(context_value)?;
    (ordinary == applied && gaming < ordinary).then_some(gaming)
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Change {
    ApplyServer {
        fingerprint: String,
    },
    ApplyModel {
        name: String,
        context: u64,
        gaming: Option<u64>,
        fingerprint: String,
        #[serde(default)]
        gpu: bool,
    },
    ResetModel {
        name: String,
    },
    ResetPanel,
}

impl Change {
    pub(crate) fn validate(&self) -> Result<(), String> {
        match self {
            Self::ApplyServer { fingerprint } | Self::ApplyModel { fingerprint, .. }
                if !valid_fingerprint(fingerprint) =>
            {
                return Err("Re-check this PC before applying a suggestion.".into());
            }
            _ => {}
        }
        if let Self::ApplyModel {
            name,
            context,
            gaming,
            ..
        } = self
        {
            crate::remote_ollama::server_refusal(name, "Fit suggestions are for Ollama's models.")?;
            crate::chat::service::check_model_name(name)?;
            if crate::remote_ollama::is_remote(name) {
                return Err("Fit can only be applied to a local model.".into());
            }
            validate_context(*context)?;
            if let Some(n) = gaming {
                validate_context(*n)?;
                if n >= context {
                    return Err(
                        "The gaming context must be smaller than the regular context.".into(),
                    );
                }
            }
        }
        Ok(())
    }

    pub(crate) fn save(self, store: &SettingsStore) -> Result<(), String> {
        self.save_with_verification(store, None)
    }

    pub(super) fn save_with_verification(
        self,
        store: &SettingsStore,
        verification: Option<Verification>,
    ) -> Result<(), String> {
        match &self {
            Self::ApplyServer { fingerprint } => {
                let approval = json!({"fingerprint": fingerprint}).to_string();
                write_atomic(&approval_file(store), approval.as_bytes())
                    .map_err(|e| format!("Could not save the approval for this PC: {e}"))?;
            }
            Self::ResetPanel => match std::fs::remove_file(approval_file(store)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!("Could not remove the approval for this PC: {e}"));
                }
                _ => {}
            },
            _ => {}
        }
        store
            .update(|settings| self.update(settings, verification))
            .map(|_| ())
            .map_err(crate::settings::service::store_error)
    }

    fn update(self, settings: &mut Settings, verification: Option<Verification>) {
        match self {
            Self::ApplyServer { fingerprint } => settings.set(PC, fingerprint),
            Self::ApplyModel {
                name,
                context,
                gaming,
                fingerprint,
                ..
            } => {
                let requested = context;
                let requested_gaming = gaming;
                let context = verification.map_or(context, |check| check.context);
                let gaming = gaming.filter(|&n| n < context);
                let mut prefs = settings
                    .per_model()
                    .get(&name)
                    .and_then(JsonValue::as_object)
                    .cloned()
                    .unwrap_or_default();
                let mut options = prefs
                    .get("options")
                    .and_then(JsonValue::as_object)
                    .cloned()
                    .unwrap_or_default();
                let previous = prefs
                    .get(MODEL)
                    .and_then(JsonValue::as_object)
                    .filter(|fit| {
                        fit.get("context").and_then(context_value)
                            == options.get(CONTEXT).and_then(context_value)
                    })
                    .and_then(|fit| fit.get("previous"))
                    .cloned()
                    .or_else(|| options.get(CONTEXT).cloned())
                    .unwrap_or(JsonValue::Null);
                options.insert(CONTEXT, context);
                prefs.insert("options", options);
                let cache = fields(&fingerprint)
                    .and_then(|f| f.get("cache").filter(|v| *v == PC_FIT_CACHE_TYPE).cloned())
                    .unwrap_or_else(|| "f16".into());
                prefs.insert(MODEL, JsonValue::from(json!({"context": context, "gaming": gaming, "fingerprint": fingerprint, "budgetCache": cache,
                    "verification": verification, "requested": requested, "requestedGaming": requested_gaming,
                    "previous": previous.to_serde_json()})));
                settings.per_model_mut().insert(name, prefs);
            }
            Self::ResetModel { name } => reset_model(settings, &name),
            Self::ResetPanel => {
                settings.set(PC, JsonValue::Null);
                let names: Vec<_> = settings
                    .per_model()
                    .iter()
                    .filter(|(_, prefs)| prefs.as_object().is_some_and(|p| p.get(MODEL).is_some()))
                    .map(|(name, _)| name.to_owned())
                    .collect();
                for name in names {
                    reset_model(settings, &name);
                }
            }
        }
    }
}

fn reset_model(settings: &mut Settings, name: &str) {
    let Some(mut prefs) = settings
        .per_model()
        .get(name)
        .and_then(JsonValue::as_object)
        .cloned()
    else {
        return;
    };
    let Some(fit) = prefs.remove(MODEL) else {
        return;
    };
    if let Some(fit) = fit.as_object()
        && let Some(mut options) = prefs.get("options").and_then(JsonValue::as_object).cloned()
        && let Some(current) = options.get(CONTEXT).and_then(context_value)
        && Some(current) == fit.get("context").and_then(context_value)
    {
        if let Some(previous) = fit
            .get("previous")
            .filter(|v| !matches!(v, JsonValue::Null))
        {
            options.insert(CONTEXT, previous.clone());
        } else {
            options.remove(CONTEXT);
        }
        prefs.insert("options", options);
    }
    settings.per_model_mut().insert(name, prefs);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    const NAME: &str = "sample:7b";
    const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    /// A complete fingerprint, as a snapshot with every reading hands it to the page.
    fn complete() -> String {
        fingerprint(
            &json!({"ramBytes": 64, "gpu": {"bytes": 100}}),
            Some("1.0"),
            Some(&[]),
        )
    }

    fn apply(settings: &mut Settings, context: u64, gaming: u64) {
        let change = Change::ApplyModel {
            name: NAME.into(),
            context,
            gaming: Some(gaming),
            fingerprint: complete(),
            gpu: true,
        };
        change.validate().unwrap();
        change.update(settings, None);
    }

    #[test]
    fn fit_verification_caps_attempts_and_keeps_the_last_measured_context() {
        let mut tried = Vec::new();
        let result = verify_context(65_536, true, |n| {
            tried.push(n);
            Ok(false)
        });
        assert_eq!(tried, [65_536, 49_152, 36_864, 24_576]);
        assert_eq!(
            result,
            Verification {
                context: 24_576,
                status: VerificationStatus::Spilled
            }
        );
        let unavailable =
            verify_context(65_536, true, |_| Err(VerificationStatus::OllamaUnavailable));
        assert_eq!(
            unavailable,
            Verification {
                context: 65_536,
                status: VerificationStatus::OllamaUnavailable
            }
        );
        let mut tried = Vec::new();
        verify_context(65_536, false, |n| {
            tried.push(n);
            Ok(false)
        });
        assert_eq!(tried, [65_536]);
    }

    #[test]
    fn applied_fit_saves_the_verified_context_and_drops_an_invalid_gaming_context() {
        let mut settings = Settings::clean(&JsonValue::from(json!({
            "perModel": {NAME: {"options": {"num_ctx": 4096}}}
        })));
        Change::ApplyModel {
            name: NAME.into(),
            context: 65_536,
            gaming: Some(32_768),
            fingerprint: complete(),
            gpu: true,
        }
        .update(
            &mut settings,
            Some(Verification {
                context: 24_576,
                status: VerificationStatus::Fits,
            }),
        );
        let prefs = settings.per_model().get(NAME).unwrap().to_serde_json();
        assert_eq!(prefs["options"][CONTEXT], 24_576);
        assert_eq!(
            prefs[MODEL]["verification"],
            json!({"context": 24576, "status": "fits"})
        );
        assert_eq!(prefs[MODEL]["requested"], 65_536);
        assert_eq!(prefs[MODEL]["requestedGaming"], 32_768);
        assert_eq!(gaming_context(&settings, NAME), None);
        Change::ResetModel { name: NAME.into() }.update(&mut settings, None);
        assert_eq!(
            settings
                .model_prefs(NAME)
                .options
                .get(CONTEXT)
                .and_then(context_value),
            Some(4096)
        );
    }

    #[test]
    fn reset_restores_the_manual_context_after_reapplying_and_preserves_other_prefs() {
        let mut settings = Settings::clean(&JsonValue::from(json!({
            "perModel": {NAME: {"think": true, "options": {"num_ctx": 4096, "temperature": 0.5}}}
        })));
        let before = settings.model_prefs(NAME);
        apply(&mut settings, 8192, 1024);
        assert_eq!(gaming_context(&settings, NAME), Some(1024));
        apply(&mut settings, 16384, 2048);
        assert_eq!(gaming_context(&settings, NAME), Some(2048));
        Change::ResetModel { name: NAME.into() }.update(&mut settings, None);
        assert_eq!(settings.model_prefs(NAME), before);
        assert_eq!(gaming_context(&settings, NAME), None);
    }

    #[test]
    fn panel_reset_disables_server_fit_and_removes_the_added_context() {
        let dir = TempDir::new();
        let store = SettingsStore::open(&dir.0).unwrap();
        assert!(!pc_enabled(&store));
        Change::ApplyServer {
            fingerprint: complete(),
        }
        .save(&store)
        .unwrap();
        store
            .update(|settings| apply(settings, 8192, 2048))
            .unwrap();
        assert!(pc_enabled(&store));
        Change::ResetPanel.save(&store).unwrap();
        assert!(!pc_enabled(&store));
        let settings = store.get().unwrap();
        assert!(settings.model_prefs(NAME).options.get(CONTEXT).is_none());
        assert_eq!(gaming_context(&settings, NAME), None);
    }

    #[test]
    fn restored_or_edited_settings_never_switch_the_server_preset_on() {
        let here = TempDir::new();
        let store = SettingsStore::open(&here.0).unwrap();
        let fingerprint = complete();
        let set = |store: &SettingsStore, value: &str| {
            store
                .update(|settings| settings.set(PC, value.to_owned()))
                .unwrap();
        };
        // A hand edit, or a restore, with a well-formed value but no Apply here.
        set(&store, &fingerprint);
        assert!(!pc_enabled(&store));
        set(&store, KEY);
        assert!(!pc_enabled(&store));

        let apply = Change::ApplyServer {
            fingerprint: fingerprint.clone(),
        };
        apply.validate().unwrap();
        apply.save(&store).unwrap();
        assert!(pc_enabled(&store));

        // The same settings file on another PC (its data folder holds no approval).
        let there = TempDir::new();
        std::fs::create_dir_all(&there.0).unwrap();
        std::fs::copy(store.file(), there.0.join("settings.json")).unwrap();
        let restored = SettingsStore::open(&there.0).unwrap();
        assert!(!pc_enabled(&restored));

        // A different value than the approved one.
        set(
            &store,
            &fingerprint.replace("100", "101").replace("1.0", "1.1"),
        );
        assert!(!pc_enabled(&store));
        // Reset revokes: restoring a backup from before it does not switch the preset on.
        set(&store, &fingerprint);
        assert!(pc_enabled(&store));
        Change::ResetPanel.save(&store).unwrap();
        set(&store, &fingerprint);
        assert!(!pc_enabled(&store));
        // A backup can neither hold nor bring in the approval.
        assert!(crate::data::layout::check_rel_path(APPROVAL).is_err());
    }

    #[test]
    fn a_reading_that_failed_is_not_a_hardware_change() {
        let hardware = |ram: Option<u64>, state: &str, bytes: Option<u64>| {
            json!({"processor": "cpu", "ramBytes": ram,
                   "gpu": {"name": "card", "count": 1, "bytes": bytes, "state": state}})
        };
        let saved = fingerprint(&hardware(Some(64), "ok", Some(100)), Some("1.0"), Some(&[]));
        assert!(valid_fingerprint(&saved));

        // Nothing could be read: nothing differs, and there is nothing to apply against.
        let unread = fingerprint(&hardware(None, "unavailable", None), None, None);
        assert!(!differs(Some(&saved), Some(&unread)));
        assert!(!valid_fingerprint(&unread));
        // What could be read is still compared while the card is silent.
        let upgraded = fingerprint(&hardware(Some(64), "unavailable", None), Some("1.1"), None);
        assert!(differs(Some(&saved), Some(&upgraded)));

        // A card confirmed absent is a reading, and a change.
        let removed = fingerprint(&hardware(Some(64), "absent", None), Some("1.0"), Some(&[]));
        assert!(differs(Some(&saved), Some(&removed)));
        assert!(valid_fingerprint(&removed));
        // A saved value that cannot be read asks for a review.
        assert!(differs(Some(KEY), Some(&saved)));
    }

    #[test]
    fn a_changed_cache_preset_is_noticed_by_model_fits_but_not_by_the_server_fit() {
        let accepted = with_cache(complete(), false, Some(false));
        for later in [
            with_cache(complete(), true, Some(false)),
            with_cache(complete(), false, Some(true)),
        ] {
            assert!(differs(Some(&accepted), Some(&later)));
            assert!(!differs(
                Some(&without_cache(&accepted)),
                Some(&without_cache(&later))
            ));
        }
        // With no server answering the running cache type is unknown, not changed.
        assert!(!differs(
            Some(&accepted),
            Some(&with_cache(complete(), false, None))
        ));
    }

    #[test]
    fn applied_fit_records_the_cache_from_its_fingerprint() {
        let mut settings = Settings::clean(&JsonValue::from(json!({})));
        for (running, expected) in [(false, "f16"), (true, PC_FIT_CACHE_TYPE)] {
            Change::ApplyModel {
                name: NAME.into(),
                context: 8192,
                gaming: None,
                fingerprint: with_cache(complete(), true, Some(running)),
                gpu: true,
            }
            .update(&mut settings, None);
            let prefs = settings.per_model().get(NAME).unwrap().as_object().unwrap();
            let fit = prefs.get(MODEL).unwrap().as_object().unwrap();
            assert_eq!(
                fit.get("budgetCache").and_then(JsonValue::as_str),
                Some(expected)
            );
        }
    }

    #[test]
    fn fingerprint_detects_inputs_that_affect_fit_but_ignores_inventory_order() {
        let gpu = json!({"gpu": {"bytes": 100}});
        let models = ["one", "two"].map(|name| ModelSummary {
            name: name.into(),
            digest: Some(KEY.into()),
            size: Some(200),
            modified_at: None,
            family: None,
            parameter_size: None,
            quantization: None,
        });
        let key = fingerprint(&gpu, Some("1.0"), Some(&models));
        let mut updated = models;
        updated.reverse();
        assert_eq!(key, fingerprint(&gpu, Some("1.0"), Some(&updated)));
        assert_ne!(key, fingerprint(&gpu, Some("1.1"), Some(&updated)));
        assert_ne!(
            key,
            fingerprint(&json!({"gpu": {"bytes": 200}}), Some("1.0"), Some(&updated))
        );
        updated[0].size = Some(500);
        assert_ne!(key, fingerprint(&gpu, Some("1.0"), Some(&updated)));
        assert!(!differs(Some(&key), None));
    }
}
