//! Model discovery: which local models exist, what they can do, and which are loaded.
//! Cloud models are never offered: this app is local only.

use crate::client::OllamaClient;
use crate::error::{ErrorKind, OllamaError, Result};
use crate::http::CancelToken;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::time::Duration;

/// True for models that run on someone else's server (Ollama's `:cloud` / `-cloud` tags or a
/// `remote_host`/`remote_model` field).
pub fn is_cloud_model(name: &str, entry: &Value) -> bool {
    let remote = ["remote_host", "remote_model"]
        .iter()
        .any(|k| entry.get(k).is_some_and(|v| !v.is_null()));
    let lower = name.to_ascii_lowercase();
    let cloud_suffix = lower
        .strip_suffix("cloud")
        .is_some_and(|rest| rest.is_empty() || rest.ends_with(':') || rest.ends_with('-'));
    remote || cloud_suffix
}

/// Parses Ollama's `parameters` text block (`num_ctx 8192\nstop "<x>"`). Numbers become
/// numbers, quoted values are unquoted, and repeated `stop` lines are collected into a list.
pub fn parse_parameters(text: &str) -> Map<String, Value> {
    let mut out = Map::new();
    for raw in text.lines() {
        let line = raw.trim();
        let Some(space) = line.find(char::is_whitespace) else {
            continue;
        };
        let key = &line[..space];
        let mut value = line[space..].trim();
        if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
            value = &value[1..value.len() - 1];
        }
        let parsed = match value.parse::<f64>() {
            Ok(n) if !value.is_empty() && n.is_finite() => json!(n),
            _ => Value::String(value.to_owned()),
        };
        if key == "stop" {
            let text = match &parsed {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            match out
                .entry("stop")
                .or_insert_with(|| Value::Array(Vec::new()))
            {
                Value::Array(list) => list.push(Value::String(text)),
                _ => unreachable!("stop is always a list"),
            }
        } else {
            out.insert(key.to_owned(), parsed);
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ModelSummary {
    pub name: String,
    pub digest: Option<String>,
    pub size: Option<u64>,
    pub modified_at: Option<String>,
    pub family: Option<String>,
    pub parameter_size: Option<String>,
    pub quantization: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ModelDetails {
    pub name: String,
    pub family: Option<String>,
    pub parameter_size: Option<String>,
    pub quantization: Option<String>,
    pub format: Option<String>,
    /// The longest context the model was trained for.
    pub max_context: Option<u64>,
    /// `num_ctx` from the model's own parameters, if set.
    pub configured_context: Option<u64>,
    pub parameters: Map<String, Value>,
    pub capabilities: Vec<String>,
    pub vision: bool,
    pub tools: bool,
    pub thinking: bool,
    /// The attention shape from `model_info`, for estimating the context's memory (KV cache).
    pub shape: ModelShape,
}

/// What `/api/show`'s `model_info` says about the model's layers and attention, each `None`
/// when it is not given. Scalar dimensions retain the largest value of a per-layer list as
/// a fallback when its layout cannot be used.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelShape {
    /// `<arch>.block_count`: the number of layers.
    pub layers: Option<u64>,
    /// `<arch>.attention.head_count`.
    pub heads: Option<u64>,
    /// `<arch>.attention.head_count_kv` (fewer than `heads` with grouped-query attention).
    pub kv_heads: Option<u64>,
    pub kv_heads_by_layer: Option<Vec<u64>>,
    /// `<arch>.embedding_length`.
    pub embedding: Option<u64>,
    /// `<arch>.attention.key_length` and `value_length`, when the model sets them.
    pub key_length: Option<u64>,
    pub value_length: Option<u64>,
    pub key_length_swa: Option<u64>,
    pub value_length_swa: Option<u64>,
    pub sliding_window: Option<u64>,
    pub sliding_window_pattern: Option<Vec<bool>>,
    pub recurrent_layers: Option<Vec<bool>>,
}

impl ModelShape {
    fn read(info: &Value) -> Self {
        let Some(arch) = info.get("general.architecture").and_then(Value::as_str) else {
            return Self::default();
        };
        let get = |key: &str| info.get(format!("{arch}.{key}"));
        let n = |key: &str| {
            let v = get(key)?;
            v.as_u64()
                .or_else(|| v.as_array()?.iter().filter_map(Value::as_u64).max())
                .filter(|n| *n > 0)
        };
        let layers = n("block_count");
        let per_layer = |key| {
            let list = get(key)?.as_array()?;
            (u64::try_from(list.len()).ok() == layers && !list.is_empty()).then_some(list)
        };
        let flags = |key| per_layer(key)?.iter().map(Value::as_bool).collect();
        Self {
            layers,
            heads: n("attention.head_count"),
            kv_heads: n("attention.head_count_kv"),
            kv_heads_by_layer: per_layer("attention.head_count_kv")
                .and_then(|list| list.iter().map(Value::as_u64).collect()),
            embedding: n("embedding_length"),
            key_length: n("attention.key_length"),
            value_length: n("attention.value_length"),
            key_length_swa: n("attention.key_length_swa"),
            value_length_swa: n("attention.value_length_swa"),
            sliding_window: n("attention.sliding_window"),
            sliding_window_pattern: flags("attention.sliding_window_pattern"),
            recurrent_layers: flags("attention.recurrent_layers").or_else(|| {
                // Qwen3.5 places full attention on every Nth block, counting from one.
                if !matches!(arch, "qwen35" | "qwen35moe") {
                    return None;
                }
                let interval = n("full_attention_interval")?;
                let layers = layers.filter(|count| *count <= 1024 && interval <= *count)?;
                Some((1..=layers).map(|layer| layer % interval != 0).collect())
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoadedModel {
    pub name: String,
    pub size: Option<u64>,
    pub size_vram: Option<u64>,
    pub context_length: Option<u64>,
    pub expires_at: Option<String>,
}

fn s(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn u(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_u64)
}

fn name_of(m: &Value) -> Option<String> {
    s(m, "name")
        .or_else(|| s(m, "model"))
        .filter(|n| !n.is_empty())
}

fn list_of<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

impl OllamaClient {
    /// Ollama's version, or `None` if the reply has none. Errors if Ollama is not answering.
    pub fn version(&self) -> Result<Option<String>> {
        let v = self.get_json("/api/version", Duration::from_secs(3))?;
        Ok(s(&v, "version"))
    }

    /// Installed local models, sorted by name. Cloud models are left out.
    pub fn list_models(&self) -> Result<Vec<ModelSummary>> {
        self.list_models_cancellable(&CancelToken::new())
    }

    pub fn list_models_cancellable(&self, cancel: &CancelToken) -> Result<Vec<ModelSummary>> {
        let v = self.call("GET", "/api/tags", None, self.timeout, cancel)?;
        let mut models: Vec<ModelSummary> = list_of(&v, "models")
            .iter()
            .filter_map(|m| {
                let name = name_of(m)?;
                if is_cloud_model(&name, m) {
                    return None;
                }
                let details = m.get("details").unwrap_or(&Value::Null);
                Some(ModelSummary {
                    digest: s(m, "digest"),
                    size: u(m, "size"),
                    modified_at: s(m, "modified_at"),
                    family: s(details, "family"),
                    parameter_size: s(details, "parameter_size"),
                    quantization: s(details, "quantization_level"),
                    name,
                })
            })
            .collect();
        models.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(models)
    }

    /// What one model is and can do (`/api/show`). Refuses cloud models.
    pub fn model_details(&self, name: &str) -> Result<ModelDetails> {
        self.model_details_cancellable(name, &CancelToken::new())
    }

    pub fn model_details_cancellable(
        &self,
        name: &str,
        cancel: &CancelToken,
    ) -> Result<ModelDetails> {
        let v = self.call(
            "POST",
            "/api/show",
            Some(&json!({ "model": name })),
            self.timeout,
            cancel,
        )?;
        if is_cloud_model(name, &v) {
            return Err(OllamaError::new(
                ErrorKind::Cloud,
                "Cloud models are not available in this app",
            ));
        }
        let info = v.get("model_info").unwrap_or(&Value::Null);
        let max_context = info
            .get("general.architecture")
            .and_then(Value::as_str)
            .and_then(|arch| info.get(format!("{arch}.context_length")))
            .and_then(Value::as_u64)
            .filter(|n| *n > 0);
        let mut capabilities: Vec<String> = list_of(&v, "capabilities")
            .iter()
            .filter_map(|c| c.as_str().map(str::to_owned))
            .collect();
        let parameters =
            parse_parameters(v.get("parameters").and_then(Value::as_str).unwrap_or(""));
        let configured_context = parameters
            .get("num_ctx")
            .and_then(Value::as_f64)
            .filter(|n| *n >= 1.0 && n.fract() == 0.0)
            .map(|n| n as u64);
        let details = v.get("details").unwrap_or(&Value::Null);
        if v.get("thinking_levels")
            .and_then(Value::as_array)
            .is_some_and(|levels| {
                ["low", "medium", "high"]
                    .iter()
                    .all(|level| levels.iter().any(|v| v.as_str() == Some(*level)))
            })
            && !capabilities.iter().any(|c| c == "thinking_levels")
        {
            capabilities.push("thinking_levels".into());
        }
        let has = |c: &str| capabilities.iter().any(|x| x == c);
        Ok(ModelDetails {
            name: name.to_owned(),
            family: s(details, "family"),
            parameter_size: s(details, "parameter_size"),
            quantization: s(details, "quantization_level"),
            format: s(details, "format"),
            max_context,
            configured_context,
            vision: has("vision"),
            tools: has("tools"),
            thinking: has("thinking"),
            shape: ModelShape::read(info),
            parameters,
            capabilities,
        })
    }

    /// Models currently loaded in memory (`/api/ps`).
    pub fn loaded_models(&self) -> Result<Vec<LoadedModel>> {
        self.loaded_models_cancellable(&CancelToken::new())
    }

    pub fn loaded_models_cancellable(&self, cancel: &CancelToken) -> Result<Vec<LoadedModel>> {
        let v = self.call("GET", "/api/ps", None, self.timeout, cancel)?;
        Ok(list_of(&v, "models")
            .iter()
            .filter_map(|m| {
                Some(LoadedModel {
                    name: name_of(m)?,
                    size: u(m, "size"),
                    size_vram: u(m, "size_vram"),
                    context_length: u(m, "context_length"),
                    expires_at: s(m, "expires_at"),
                })
            })
            .collect())
    }

    /// Loads a model at the requested context with a one-token placement probe.
    pub fn probe_model_context(&self, name: &str, context: u64) -> Result<()> {
        self.post_json(
            "/api/generate",
            &json!({
                "model": name, "prompt": "Hi", "stream": false, "keep_alive": "30s",
                "options": {"num_ctx": context, "num_predict": 1}
            }),
            self.timeout,
        )
        .map(|_| ())
    }

    /// Unloads one model from memory: Ollama's documented `keep_alive: 0` request.
    pub fn unload_model(&self, name: &str) -> Result<()> {
        self.post_json(
            "/api/generate",
            &json!({ "model": name, "keep_alive": 0 }),
            self.timeout,
        )
        .map(|_| ())
    }

    /// Removes an installed model from the local model store.
    pub fn delete_model(&self, name: &str) -> Result<()> {
        self.call(
            "DELETE",
            "/api/delete",
            Some(&json!({ "model": name })),
            self.timeout,
            &CancelToken::new(),
        )
        .map(|_| ())
    }
}
