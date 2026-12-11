//! A read-only snapshot for the Models page and the explicitly accepted fit settings.
use crate::local_ai::supervisor::Supervisor;
use observatory_chats::{JsonValue, Settings, SettingsStore};
use observatory_core::{
    gpu::{GPU_SOURCE, GpuReader, GpuState},
    telemetry::{MEMORY_SOURCE, SnapshotReader},
};
use observatory_ollama::ModelSummary;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

const PC: &str = "pcFitServer";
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

    pub(crate) fn startup(&self, models: Option<&[ModelSummary]>, settings: &Settings) {
        let snapshot = self.snapshot(models, settings);
        self.changed_at_startup
            .store(snapshot["changed"] == true, Ordering::Relaxed);
    }

    pub(crate) fn snapshot(&self, models: Option<&[ModelSummary]>, settings: &Settings) -> Value {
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
        let (ram, gpu, gpu_ready) = self.readings.as_ref().map_or((None, Value::Null, false), |(sampler, reader)| {
            let now = Instant::now();
            let sample = sampler.snapshot();
            let ram = sample.sampled_at.filter(|at| now.saturating_duration_since(*at) < Duration::from_secs(5))
                .and(sample.memory_total_bytes);
            let info = reader.info();
            let vram = reader.latest(now).and_then(|gpu| gpu.memory_total_bytes).filter(|n| *n > 0);
            let known = vram.is_some() || matches!(info.state, GpuState::Unavailable(_));
            (ram, json!({"name": info.name, "count": info.count, "bytes": vram, "source": GPU_SOURCE}), known)
        });
        let hardware = json!({"processor": processor, "ramBytes": ram, "gpu": gpu});
        let fingerprint = models
            .zip(version)
            .filter(|_| ram.is_some() && gpu_ready)
            .map(|(models, version)| fingerprint(&hardware, version, models));
        let server = settings
            .get(PC)
            .and_then(JsonValue::as_str)
            .filter(|s| valid_fingerprint(s));
        let rows: serde_json::Map<String, Value> = settings.per_model().iter().filter_map(|(name, prefs)| {
            let entry = prefs.as_object()?.get(MODEL)?.as_object()?;
            Some((name.to_owned(), json!({
                "context": entry.get("context").and_then(context_value),
                "gaming": entry.get("gaming").and_then(context_value),
                "active": entry.get("context").and_then(context_value).is_some_and(|n| {
                    settings.model_prefs(name).options.get(CONTEXT).and_then(context_value) == Some(n)
                }),
                "changed": differs(entry.get("fingerprint").and_then(JsonValue::as_str), fingerprint.as_deref()),
            })))
        }).collect();
        let server_changed = differs(server, fingerprint.as_deref());
        let changed = server_changed || rows.values().any(|row| row["changed"] == true);
        json!({
            "hardware": hardware, "ramSource": MEMORY_SOURCE,
            "version": version, "owner": status.as_ref().and_then(|s| s.owner),
            "serverApplied": server.is_some(), "serverChanged": server_changed,
            "serverRunning": local && self.supervisor.running_pc_fit(),
            "gameEnabled": crate::game_mode::enabled(settings, crate::game_mode::ENABLED),
            "rows": rows, "fingerprint": fingerprint, "changed": changed,
            "changedAtStartup": fingerprint.is_none() && self.changed_at_startup.load(Ordering::Relaxed),
        })
    }
}

fn differs(saved: Option<&str>, current: Option<&str>) -> bool {
    saved
        .zip(current)
        .is_some_and(|(saved, current)| saved != current)
}

fn fingerprint(hardware: &Value, version: &str, models: &[ModelSummary]) -> String {
    let mut entries: Vec<_> = models
        .iter()
        .map(|model| (&model.name, &model.digest, model.size, &model.modified_at))
        .collect();
    entries.sort_unstable();
    Sha256::digest(json!([hardware, version, entries]).to_string())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn pc_enabled(settings: &Settings) -> bool {
    settings
        .get(PC)
        .and_then(JsonValue::as_str)
        .is_some_and(valid_fingerprint)
}

fn valid_fingerprint(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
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
        store
            .update(|settings| self.update(settings))
            .map(|_| ())
            .map_err(crate::settings::service::store_error)
    }

    fn update(self, settings: &mut Settings) {
        match self {
            Self::ApplyServer { fingerprint } => settings.set(PC, fingerprint),
            Self::ApplyModel {
                name,
                context,
                gaming,
                fingerprint,
            } => {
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
                prefs.insert(MODEL, JsonValue::from(json!({"context": context, "gaming": gaming, "fingerprint": fingerprint, "previous": previous.to_serde_json()})));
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

    const NAME: &str = "sample:7b";
    const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn apply(settings: &mut Settings, context: u64, gaming: u64) {
        let change = Change::ApplyModel {
            name: NAME.into(),
            context,
            gaming: Some(gaming),
            fingerprint: KEY.into(),
        };
        change.validate().unwrap();
        change.update(settings);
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
        Change::ResetModel { name: NAME.into() }.update(&mut settings);
        assert_eq!(settings.model_prefs(NAME), before);
        assert_eq!(gaming_context(&settings, NAME), None);
    }

    #[test]
    fn panel_reset_disables_server_fit_and_removes_the_added_context() {
        let mut settings = Settings::default();
        assert!(!pc_enabled(&settings));
        Change::ApplyServer {
            fingerprint: KEY.into(),
        }
        .update(&mut settings);
        apply(&mut settings, 8192, 2048);
        assert!(pc_enabled(&settings));
        Change::ResetPanel.update(&mut settings);
        assert!(!pc_enabled(&settings));
        assert!(settings.model_prefs(NAME).options.get(CONTEXT).is_none());
        assert_eq!(gaming_context(&settings, NAME), None);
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
        let key = fingerprint(&gpu, "1.0", &models);
        let mut updated = models;
        updated.reverse();
        assert_eq!(key, fingerprint(&gpu, "1.0", &updated));
        assert_ne!(key, fingerprint(&gpu, "1.1", &updated));
        assert_ne!(
            key,
            fingerprint(&json!({"gpu": {"bytes": 200}}), "1.0", &updated)
        );
        updated[0].size = Some(500);
        assert_ne!(key, fingerprint(&gpu, "1.0", &updated));
        assert!(!differs(Some(&key), None));
    }
}
