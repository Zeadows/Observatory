//! Public catalogs, requested only by the Discover search command. Neither response bodies
//! nor query text are logged. No remote markup, URLs, or credentials cross into the page.
use crate::{applog, local_ai::names::pull_name, permissions::confirm::dialog_text};
use reqwest::{Client, Url};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const OLLAMA: &str = "https://ollama.com";
const HF: &str = "https://huggingface.co";
const MAX_BODY: usize = 2 * 1024 * 1024;
const MAX_MODELS: usize = 6;
const MAX_CHOICES: usize = 40;

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Model {
    name: String,
    licence: Option<String>,
    warnings: Vec<String>,
    choices: Vec<Choice>,
    error: Option<String>,
    more_choices: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Choice {
    label: String,
    size_bytes: Option<u64>,
    quant: Option<String>,
    pull_name: Option<String>,
    sharded: bool,
}

#[derive(Serialize)]
struct Source {
    models: Vec<Model>,
    error: Option<String>,
}

impl From<Result<Vec<Model>, String>> for Source {
    fn from(result: Result<Vec<Model>, String>) -> Self {
        match result {
            Ok(models) => Self {
                models,
                error: None,
            },
            Err(error) => Self {
                models: Vec::new(),
                error: Some(error),
            },
        }
    }
}

#[derive(Serialize)]
pub struct Search {
    ollama: Source,
    hugging_face: Source,
}

/// One catalog search at a time: a second press while one runs is refused, not queued.
pub struct SingleFlight(AtomicBool);

/// Held while a search runs; dropping it (finished, failed or abandoned) frees the slot.
pub struct Flight<'a>(&'a AtomicBool);

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl SingleFlight {
    pub const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    pub fn start(&self) -> Result<Flight<'_>, String> {
        if self.0.swap(true, Ordering::AcqRel) {
            return Err("A model search is already running. Wait for it to finish.".into());
        }
        Ok(Flight(&self.0))
    }
}

/// The app's one search slot (the Discover command).
pub static SEARCHES: SingleFlight = SingleFlight::new();

pub async fn search(query: &str) -> Result<Search, String> {
    let query = query.trim();
    if query.is_empty() || query.chars().count() > 100 || query.chars().any(char::is_control) {
        return Err("Enter a model name or search phrase up to 100 characters.".into());
    }
    let client = Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|_| "Could not start the catalog search.")?;
    applog::event(
        applog::Level::Info,
        "models",
        "catalog search",
        &[("hosts", "ollama.com, huggingface.co".into())],
    );
    let (ollama, hugging_face) = pair(
        ollama(client.clone(), query.to_owned()),
        hf(client, query.to_owned()),
    )
    .await;
    Ok(Search {
        ollama: ollama.into(),
        hugging_face: hugging_face.into(),
    })
}

async fn pair<T: Send + 'static>(
    a: impl Future<Output = Result<T, String>> + Send + 'static,
    b: impl Future<Output = Result<T, String>> + Send + 'static,
) -> (Result<T, String>, Result<T, String>) {
    let a = tauri::async_runtime::spawn(a);
    let b = tauri::async_runtime::spawn(b);
    let error = |_| "The catalog request stopped. Try searching again.".to_owned();
    (
        a.await.map_err(error).and_then(|r| r),
        b.await.map_err(error).and_then(|r| r),
    )
}

fn endpoint(base: &str, path: &str) -> Url {
    let mut url = Url::parse(base).expect("catalog base is constant");
    url.set_path(path);
    url
}

async fn read(client: &Client, url: Url) -> Result<String, String> {
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|_| "The catalog did not answer. Check your connection and try again.")?;
    if !response.status().is_success() {
        return Err(format!(
            "The catalog returned HTTP {}. Try again later.",
            response.status().as_u16()
        ));
    }
    let too_large = "The catalog reply was too large. Try a more specific search.";
    if response
        .content_length()
        .is_some_and(|n| n > MAX_BODY as u64)
    {
        return Err(too_large.into());
    }
    let mut body = Vec::new();
    while let Some(part) = response
        .chunk()
        .await
        .map_err(|_| "The catalog reply was interrupted.")?
    {
        if part.len() > MAX_BODY - body.len() {
            return Err(too_large.into());
        }
        body.extend_from_slice(&part);
    }
    String::from_utf8(body).map_err(|_| "The catalog sent unreadable text.".into())
}

async fn ollama(client: Client, query: String) -> Result<Vec<Model>, String> {
    let mut url = endpoint(OLLAMA, "/search");
    url.query_pairs_mut()
        .append_pair("q", &query)
        .append_pair("c", "local");
    let body = read(&client, url).await?;
    let names = ollama_names(&body)?;
    let requests: Vec<_> = names
        .into_iter()
        .map(|name| {
            let client = client.clone();
            tauri::async_runtime::spawn(async move {
                let tags = endpoint(OLLAMA, &format!("/library/{name}/tags"));
                let card = endpoint(OLLAMA, &format!("/library/{name}:latest"));
                let tags_client = client.clone();
                let (tags, card) =
                    pair(async move { read(&tags_client, tags).await }, async move {
                        read(&client, card).await
                    })
                    .await;
                let mut model = Model {
                    name: name.clone(),
                    ..Default::default()
                };
                let (licence, quant) = card.as_deref().ok().map(ollama_card).unwrap_or_default();
                model.licence = licence;
                match tags {
                    Ok(tags) => {
                        let mut choices = ollama_choices(&tags, &name, quant.as_deref());
                        if choices.is_empty() {
                            model.error = Some("No downloadable local tags could be read.".into());
                        }
                        model.more_choices = choices.len() > MAX_CHOICES;
                        choices.truncate(MAX_CHOICES);
                        model.choices = choices;
                    }
                    Err(error) => model.error = Some(error),
                }
                model
            })
        })
        .collect();
    collect_models(requests).await
}

async fn collect_models(
    requests: Vec<tauri::async_runtime::JoinHandle<Model>>,
) -> Result<Vec<Model>, String> {
    let mut models = Vec::with_capacity(requests.len());
    for request in requests {
        models.push(
            request
                .await
                .map_err(|_| "The catalog request stopped. Try searching again.")?,
        );
    }
    Ok(models)
}

fn ollama_names(html: &str) -> Result<Vec<String>, String> {
    let (_, results) = html
        .split_once("id=\"searchresults\"")
        .ok_or("Ollama changed its search page. The results could not be read.")?;
    let mut seen = BTreeSet::new();
    Ok(library_links(results)
        .filter(|name| !name.contains([':', '/']) && pull_name(name).is_ok())
        .filter(|name| seen.insert(*name))
        .take(MAX_MODELS)
        .map(str::to_owned)
        .collect())
}

fn library_links(html: &str) -> impl Iterator<Item = &str> {
    html.split("<a href=\"/library/")
        .skip(1)
        .filter_map(|link| link.split_once('"').map(|(name, _)| name))
}

fn ollama_card(html: &str) -> (Option<String>, Option<String>) {
    let quant = html
        .split_once(">quantization</span>")
        .and_then(|(_, rest)| plain_fragments(rest).next())
        .and_then(quantization);
    // Read the manifest's displayed license layer. Only recognize labels we can identify.
    let licence = plain_fragments(html)
        .skip_while(|text| *text != "license")
        .nth(1)
        .and_then(|text| {
            if text.starts_with("Apache License") && text.contains("Version 2.0") {
                Some("Apache-2.0")
            } else if text.starts_with("MIT License") || text.starts_with("The MIT License") {
                Some("MIT")
            } else if text.contains("LLAMA") && text.contains("COMMUNITY LICENSE") {
                Some("Llama community licence")
            } else if text.starts_with("Gemma Terms of Use") {
                Some("Gemma Terms of Use")
            } else {
                None
            }
        })
        .map(str::to_owned);
    (licence, quant)
}

fn plain_fragments(html: &str) -> impl Iterator<Item = &str> {
    html.split('>')
        .skip(1)
        .filter_map(|part| part.split_once('<').map(|(s, _)| s.trim()))
        .filter(|part| !part.is_empty())
}

fn ollama_choices(html: &str, name: &str, default_quant: Option<&str>) -> Vec<Choice> {
    let mut seen = BTreeSet::new();
    html.split("class=\"group px-4 py-3\"")
        .skip(1)
        .filter_map(|row| {
            let tag = library_links(row).next()?;
            let version = tag.strip_prefix(name)?.strip_prefix(':')?;
            let pull_name = pull_name(tag).ok()?;
            if !seen.insert(tag) {
                return None;
            }
            let size_bytes = plain_fragments(row).find_map(display_size);
            Some(Choice {
                label: version.into(),
                size_bytes,
                quant: quantization(version).or_else(|| {
                    (version == "latest")
                        .then_some(default_quant)
                        .flatten()
                        .map(str::to_owned)
                }),
                pull_name: size_bytes.map(|_| pull_name),
                sharded: false,
            })
        })
        .collect()
}

fn display_size(text: &str) -> Option<u64> {
    let text = text.trim();
    ["KB", "MB", "GB", "TB"]
        .into_iter()
        .zip([1e3, 1e6, 1e9, 1e12])
        .find_map(|(unit, scale)| {
            let n = text.strip_suffix(unit)?.trim().parse::<f64>().ok()?;
            (n > 0.0 && n <= 1_000_000.0).then_some((n * scale).ceil() as u64)
        })
}

async fn hf(client: Client, query: String) -> Result<Vec<Model>, String> {
    let mut url = endpoint(HF, "/api/models");
    url.query_pairs_mut()
        .append_pair("search", &query)
        .append_pair("filter", "gguf")
        .append_pair("limit", &MAX_MODELS.to_string())
        .append_pair("expand[]", "tags")
        .append_pair("expand[]", "gated")
        .append_pair("expand[]", "cardData");
    let body = read(&client, url).await?;
    let entries: Vec<Value> = serde_json::from_str(&body)
        .map_err(|_| "Hugging Face returned a model list Observatory could not read.")?;
    let requests: Vec<_> = entries
        .into_iter()
        .take(MAX_MODELS)
        .filter_map(|entry| {
            let repo = entry["id"].as_str()?;
            if repo.contains(':') {
                return None;
            }
            let name = pull_name(&format!("hf.co/{repo}")).ok()?;
            let tree = endpoint(HF, &format!("/api/models/{repo}/tree/main"));
            let client = client.clone();
            Some(tauri::async_runtime::spawn(async move {
                let mut tree = tree;
                tree.query_pairs_mut()
                    .append_pair("recursive", "true")
                    .append_pair("limit", "500");
                let mut model = hf_card(&entry, name);
                match read(&client, tree).await.and_then(|body| {
                    serde_json::from_str::<Vec<Value>>(&body).map_err(|_| {
                        "Hugging Face returned a file list Observatory could not read.".into()
                    })
                }) {
                    Ok(files) => {
                        let mut choices = hf_choices(
                            &model.name,
                            &files,
                            entry["gated"].as_bool() == Some(false),
                        );
                        model.more_choices = choices.len() > MAX_CHOICES || files.len() >= 500;
                        choices.truncate(MAX_CHOICES);
                        model.choices = choices;
                    }
                    Err(error) => model.error = Some(error),
                }
                model
            }))
        })
        .collect();
    collect_models(requests).await
}

fn hf_card(entry: &Value, name: String) -> Model {
    let tags = entry["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(entry["cardData"]["tags"].as_array().into_iter().flatten())
        .filter_map(Value::as_str);
    let licence = entry["cardData"]["license"]
        .as_str()
        .or_else(|| tags.clone().find_map(|tag| tag.strip_prefix("license:")))
        .and_then(short_label);
    let mut warnings: BTreeSet<_> = tags
        .filter_map(|tag| match tag.to_ascii_lowercase().as_str() {
            "nsfw" => Some("NSFW".into()),
            "adult" | "18+" | "explicit" | "uncensored" => short_label(tag),
            _ => tag.strip_prefix("content-warning:").and_then(short_label),
        })
        .take(8)
        .collect();
    let card = &entry["cardData"];
    if let Some(warning) = card["content_warning"].as_str().and_then(short_label) {
        warnings.insert(warning);
    }
    if entry["gated"].as_bool() != Some(false) {
        warnings.insert("Access may require Hugging Face approval".into());
    }
    Model {
        name,
        licence,
        warnings: warnings.into_iter().collect(),
        ..Default::default()
    }
}

fn short_label(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty() && value.len() <= 120 && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

fn hf_choices(repo: &str, files: &[Value], public: bool) -> Vec<Choice> {
    let mut single = Vec::new();
    let mut groups = BTreeMap::<(&str, u32), BTreeMap<u32, Option<u64>>>::new();
    for item in files {
        let Some(path) = item["path"].as_str().filter(|s| s.len() <= 240) else {
            continue;
        };
        if item["type"] != "file" || !path.to_ascii_lowercase().ends_with(".gguf") {
            continue;
        }
        let size = item["size"].as_u64().filter(|size| *size > 0);
        let filename = path.rsplit('/').next().unwrap_or(path);
        let lower = filename.to_ascii_lowercase();
        if lower.contains("mmproj") || lower.starts_with("projector") {
            continue;
        }
        if let Some((base, index, count)) = shard(path) {
            groups.entry((base, count)).or_default().insert(index, size);
        } else {
            let pull_name = (size.is_some() && public && !path.contains('/'))
                .then(|| pull_name(&format!("{repo}:{path}")).ok())
                .flatten();
            single.push(Choice {
                label: dialog_text(path),
                size_bytes: size,
                quant: quantization(filename),
                pull_name,
                sharded: false,
            });
        }
    }
    single.sort_by_key(|choice| {
        (
            choice.pull_name.is_none(),
            choice.size_bytes.unwrap_or(u64::MAX),
        )
    });
    let sharded: Vec<_> = groups
        .into_iter()
        .map(|((base, count), sizes)| Choice {
            label: format!("{} ({count} files)", dialog_text(base)),
            size_bytes: (sizes.len() == count as usize)
                .then(|| {
                    sizes
                        .values()
                        .try_fold(0u64, |total, next| total.checked_add((*next)?))
                })
                .flatten(),
            quant: quantization(base.rsplit('/').next().unwrap_or(base)),
            pull_name: None,
            sharded: true,
        })
        .collect();
    // Include the sharded choices in the visible list even when many single-file quants exist.
    if !sharded.is_empty() && single.len() >= MAX_CHOICES {
        single.insert(
            MAX_CHOICES - 1,
            sharded.into_iter().next().expect("nonempty"),
        );
    } else {
        single.extend(sharded);
    }
    single
}

fn shard(path: &str) -> Option<(&str, u32, u32)> {
    let (prefix, _) = path.rsplit_once('.')?;
    let (left, count) = prefix.rsplit_once("-of-")?;
    let (base, index) = left.rsplit_once('-')?;
    if index.len() != 5 || count.len() != 5 {
        return None;
    }
    let (index, count) = (index.parse().ok()?, count.parse().ok()?);
    (index > 0 && count > 1 && index <= count).then_some((base, index, count))
}

fn quantization(input: &str) -> Option<String> {
    let upper = input.to_ascii_uppercase();
    let mut parts = upper.split(['-', '.', '/']).rev().peekable();
    while let Some(part) = parts.next() {
        let bits = part.strip_prefix("IQ").or_else(|| part.strip_prefix('Q'));
        let known = bits.is_some_and(|bits| {
            bits.split_once('_').is_some_and(|(n, suffix)| {
                matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "8")
                    && !suffix.is_empty()
                    && suffix.len() <= 9
                    && suffix
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        }) || matches!(part, "F16" | "FP16" | "F32" | "FP32" | "BF16" | "MXFP4");
        if known {
            return Some(if parts.peek() == Some(&"UD") {
                format!("UD-{part}")
            } else {
                part.into()
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn public_ollama_markup_yields_only_library_names_and_local_tags() {
        let search = r#"<a href="/library/outside">Outside results</a><div id="searchresults">
            <a href="/library/sample">First</a><a href="/library/sample">Repeated</a>
            <a href="/library/../escape">Bad</a><a href="https://example.org/library/bad">Off host</a>
            <a href="/library/sample-cloud">Cloud</a></div>"#;
        assert_eq!(ollama_names(search).unwrap(), ["sample"]);
        assert!(ollama_names("<html><p>Unexpected markup</p></html>").is_err());
        let tags = r#"<div class="group px-4 py-3"><a href="/library/sample:latest">latest</a>
            <p>5.2GB</p></div><div class="group px-4 py-3"><a href="/library/sample:3b-q8_0">3B</a>
            <p>950MB</p></div><div class="group px-4 py-3"><a href="/library/sample:123b-cloud">Cloud</a>
            <p>100GB</p></div>"#;
        let choices = ollama_choices(tags, "sample", Some("Q4_K_M"));
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].quant.as_deref(), Some("Q4_K_M"));
        assert_eq!(choices[0].size_bytes, Some(5_200_000_000));
        assert_eq!(choices[1].size_bytes, Some(950_000_000));
        assert_eq!(choices[1].pull_name.as_deref(), Some("sample:3b-q8_0"));
    }

    #[test]
    fn hugging_face_choices_use_exact_filenames_and_group_complete_shards() {
        let files = [
            json!({"type":"file","path":"sample-UD-IQ2_XXS.gguf","size":190}),
            json!({"type":"file","path":"Q4_K_M/sample-Q4_K_M-00001-of-00002.gguf","size":300}),
            json!({"type":"file","path":"Q4_K_M/sample-Q4_K_M-00002-of-00002.gguf","size":100}),
            json!({"type":"file","path":"sample-Q8_0-00001-of-00003.gguf","size":200}),
            json!({"type":"file","path":"mmproj-F16.gguf","size":20}),
            json!({"type":"file","path":"<script>.gguf","size":20}),
        ];
        let result = hf_choices("hf.co/example/sample", &files, true);
        assert_eq!(result.len(), 4);
        assert_eq!(
            result[0].pull_name.as_deref(),
            Some("hf.co/example/sample:sample-UD-IQ2_XXS.gguf")
        );
        assert_eq!(result[0].quant.as_deref(), Some("UD-IQ2_XXS"));
        assert!(result[1].pull_name.is_none());
        assert!(result[2].sharded);
        assert_eq!(result[2].size_bytes, Some(400));
        assert!(result[2].pull_name.is_none());
        assert!(result[3].sharded);
        assert_eq!(result[3].size_bytes, None);
        assert!(
            hf_choices("hf.co/example/sample", &files, false)
                .iter()
                .all(|choice| choice.pull_name.is_none())
        );
    }

    #[test]
    fn hugging_face_file_labels_drop_control_and_bidi_characters() {
        let files = [
            json!({"type":"file","path":"evil\u{202E}fug.Q4_K_M\u{2066}.gguf","size":10}),
            json!({"type":"file","path":"bell\u{7}line\nbreak.gguf","size":10}),
            json!({"type":"file","path":"x\u{200F}-00001-of-00002.gguf","size":10}),
        ];
        let result = hf_choices("hf.co/example/sample", &files, true);
        let labels: Vec<_> = result.iter().map(|c| c.label.as_str()).collect();
        assert!(labels.contains(&"evilfug.Q4_K_M.gguf"), "{labels:?}");
        assert!(labels.contains(&"bell line break.gguf"), "{labels:?}");
        assert!(labels.contains(&"x (2 files)"), "{labels:?}");
        let hidden = |c: char| {
            c.is_control()
                || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}')
        };
        assert!(labels.iter().all(|l| !l.chars().any(hidden)), "{labels:?}");
        assert!(result.iter().all(|c| c.pull_name.is_none()));
    }

    #[test]
    fn a_second_search_is_refused_while_one_runs() {
        let slot = SingleFlight::new();
        let first = slot.start().unwrap();
        let refused = slot.start().err().unwrap();
        assert!(refused.contains("already running"), "{refused}");
        drop(first);
        assert!(slot.start().is_ok(), "the slot frees when the search ends");
    }

    #[test]
    fn card_data_only_exposes_declared_bounded_labels() {
        let entry = json!({
            "cardData":{"license":"apache-2.0","content_warning":"example warning"},
            "gated": false,
            "tags":["nsfw","license:other","unrelated"]
        });
        let result = hf_card(&entry, "hf.co/example/sample".into());
        assert_eq!(result.licence.as_deref(), Some("apache-2.0"));
        assert_eq!(result.warnings, ["NSFW", "example warning"]);
        assert!(short_label(&"a".repeat(121)).is_none());
        assert!(short_label("hidden\nwarning").is_none());
    }
}
