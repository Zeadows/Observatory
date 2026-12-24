//! Usage numbers against a fixture data folder (never the owner's data).

use super::*;
use crate::test_support::TempDir;
use observatory_chats::{AssistantReply, ChatStore, Message, new_message_id};

fn stats(prompt: u64, output: u64, eval: u64, total: u64) -> JsonObject {
    let mut o = JsonObject::new();
    o.insert("doneReason", "stop");
    o.insert("promptTokens", prompt);
    o.insert("outputTokens", output);
    o.insert("totalMs", total);
    o.insert("evalMs", eval);
    o
}

fn reply(
    model: &str,
    at: &str,
    stats: Option<JsonObject>,
    stopped: bool,
    error: Option<&str>,
) -> Message {
    let mut extra = JsonObject::new();
    extra.insert("loadMs", 100u64);
    Message::assistant(AssistantReply {
        id: new_message_id(),
        content: "x".to_owned(),
        model: model.to_owned(),
        created_at: at.to_owned(),
        stopped,
        error: error.map(str::to_owned),
        stats,
        extra_stats: extra,
        ..AssistantReply::default()
    })
}

/// Two chats: qwen (two counted replies, one stopped) and llama (one counted, one failed),
/// plus a damaged file and a file that is not a chat.
fn fixture(dir: &TempDir) {
    let store = ChatStore::open(&dir.0).unwrap();
    let a = store.create("qwen3:8b").unwrap();
    store
        .update(a.id(), |c| {
            c.messages_mut().extend([
                Message::user("q", Vec::new()),
                reply(
                    "qwen3:8b",
                    "2026-03-01T10:00:00.000Z",
                    Some(stats(100, 50, 1000, 2000)),
                    false,
                    None,
                ),
                Message::user("q", Vec::new()),
                reply(
                    "qwen3:8b",
                    "2026-03-02T10:00:00.000Z",
                    Some(stats(200, 150, 2000, 3000)),
                    false,
                    None,
                ),
                Message::user("q", Vec::new()),
                reply("qwen3:8b", "2026-03-03T10:00:00.000Z", None, true, None),
            ]);
            true
        })
        .unwrap();
    let b = store.create("llama3.2:3b").unwrap();
    store
        .update(b.id(), |c| {
            c.messages_mut().extend([
                Message::user("q", Vec::new()),
                reply(
                    "llama3.2:3b",
                    "2026-01-05T10:00:00.000Z",
                    Some(stats(10, 30, 500, 900)),
                    false,
                    None,
                ),
                Message::user("q", Vec::new()),
                reply(
                    "llama3.2:3b",
                    "2026-01-06T10:00:00.000Z",
                    None,
                    false,
                    Some("boom"),
                ),
                Message::user("q", Vec::new()),
                // A reply that names no model falls back to the chat's.
                reply(
                    "",
                    "2026-01-07T10:00:00.000Z",
                    Some(stats(1, 2, 0, 5)),
                    false,
                    None,
                ),
            ]);
            true
        })
        .unwrap();
    fs::write(store.dir().join("ffffffffffffffffffffffff.json"), "{broken").unwrap();
    fs::write(store.dir().join("notes.txt"), "not a chat").unwrap();
    let uploads = dir.0.join("uploads");
    fs::create_dir_all(&uploads).unwrap();
    fs::write(uploads.join("aaaaaaaaaaaaaaaaaaaaaaaa.txt"), "12345").unwrap();
    fs::write(uploads.join("aaaaaaaaaaaaaaaaaaaaaaaa.json"), "{}").unwrap();
    fs::write(dir.0.join("settings.json"), "{\"version\": 1}").unwrap();
}

#[test]
fn per_model_totals_come_from_the_saved_statistics() {
    let dir = TempDir::new();
    fixture(&dir);
    let r = read_replies(&dir.0.join("chats"));
    assert_eq!(r.chat_files, 3);
    assert_eq!(r.damaged_files, 1);
    let names: Vec<&str> = r.models.iter().map(|m| m.model.as_str()).collect();
    assert_eq!(names, ["qwen3:8b", "llama3.2:3b"], "most output first");
    let q = &r.models[0];
    assert_eq!(
        (q.replies, q.counted, q.stopped, q.failed, q.chats),
        (3, 2, 1, 0, 1)
    );
    assert_eq!((q.prompt_tokens, q.output_tokens), (300, 200));
    assert_eq!((q.eval_ms, q.total_ms), (3000, 5000));
    assert_eq!(q.tokens_per_sec, Some(66.7)); // 200 tokens in 3 s
    assert_eq!(q.first_at.as_deref(), Some("2026-03-01T10:00:00.000Z"));
    assert_eq!(q.last_at.as_deref(), Some("2026-03-03T10:00:00.000Z"));
    let l = &r.models[1];
    assert_eq!((l.replies, l.counted, l.stopped, l.failed), (3, 2, 0, 1));
    assert_eq!((l.prompt_tokens, l.output_tokens), (11, 32));
    // Speed only over replies with both numbers: 30 tokens in 0.5 s.
    assert_eq!(l.tokens_per_sec, Some(60.0));
    let t = &r.totals;
    assert_eq!((t.replies, t.counted, t.chats), (6, 4, 2));
    assert_eq!(
        (t.prompt_tokens, t.output_tokens, t.eval_ms),
        (311, 232, 3500)
    );
    assert_eq!(t.load_ms, 400);
    assert_eq!(t.first_at.as_deref(), Some("2026-01-05T10:00:00.000Z"));
    assert_eq!(t.tokens_per_sec, Some(65.7)); // 230 / 3.5 s (the 0 ms reply is left out)
}

/// A reply saved with every request's counts (M1): `usage` beside the last request's `stats`.
fn usage(requests: u64, prompt: u64, output: u64, eval: u64) -> JsonValue {
    let mut o = JsonObject::new();
    o.insert("requests", requests);
    o.insert("measured", requests);
    o.insert("promptTokens", prompt);
    o.insert("outputTokens", output);
    o.insert("evalMs", eval);
    o.insert("promptEvalMs", 30u64);
    o.insert("loadMs", 0u64);
    o.insert("totalMs", eval * 2);
    JsonValue::Object(o)
}

fn one_chat(dir: &TempDir, messages: Vec<Message>) -> ChatStore {
    let store = ChatStore::open(&dir.0).unwrap();
    let c = store.create("qwen3:8b").unwrap();
    store
        .update(c.id(), |c| {
            c.messages_mut().extend(messages);
            true
        })
        .unwrap();
    store
}

#[test]
fn three_rounds_in_one_reply_count_in_full_not_just_the_last() {
    let dir = TempDir::new();
    // Requests of 1,000, 1,500 and 2,000 prompt tokens; `stats` hold only the last one.
    let mut m = reply(
        "qwen3:8b",
        "2026-03-01T10:00:00.000Z",
        Some(stats(2000, 30, 300, 600)),
        false,
        None,
    );
    m.set("usage", usage(3, 4500, 90, 900));
    one_chat(&dir, vec![Message::user("q", Vec::new()), m]);
    let r = read_replies(&dir.0.join("chats"));
    assert!(r.complete);
    let q = &r.models[0];
    assert_eq!((q.replies, q.completed, q.counted, q.legacy), (1, 1, 1, 0));
    assert_eq!(q.requests, 3);
    assert_eq!(
        (q.prompt_tokens, q.output_tokens, q.eval_ms),
        (4500, 90, 900)
    );
    assert_eq!((q.total_ms, q.prompt_eval_ms, q.load_ms), (1800, 30, 0));
    assert_eq!(q.tokens_per_sec, Some(100.0));
}

#[test]
fn old_replies_without_usage_count_their_last_request_and_are_marked() {
    let dir = TempDir::new();
    fixture(&dir);
    let r = read_replies(&dir.0.join("chats"));
    let q = &r.models[0];
    assert_eq!((q.counted, q.legacy, q.requests), (2, 2, 2));
    assert_eq!(r.totals.legacy, 4);
}

#[test]
fn hidden_answer_versions_are_counted_too() {
    let dir = TempDir::new();
    let mut first = reply("qwen3:8b", "2026-03-01T10:00:00.000Z", None, false, None);
    first.set("usage", usage(1, 100, 10, 100));
    let store = one_chat(&dir, vec![Message::user("q", Vec::new()), first]);
    let id = store.list().unwrap()[0].id.clone();
    // Regenerate: the first answer becomes a version not shown, a second one replaces it.
    let mut second = reply("qwen3:8b", "2026-03-01T10:05:00.000Z", None, false, None);
    second.set("usage", usage(2, 300, 20, 200));
    store
        .update(&id, |c| {
            c.fork_at(1).unwrap();
            c.messages_mut().push(second);
            true
        })
        .unwrap();
    let r = read_replies(&dir.0.join("chats"));
    let q = &r.models[0];
    assert_eq!((q.replies, q.hidden, q.completed), (2, 1, 2));
    assert_eq!((q.requests, q.prompt_tokens, q.output_tokens), (3, 400, 30));
    assert_eq!(q.chats, 1);
}

#[test]
fn a_stop_or_failure_after_a_successful_request_is_not_a_normal_reply() {
    let dir = TempDir::new();
    // The first request was answered, then the owner pressed Stop during the second.
    let mut stopped = reply(
        "qwen3:8b",
        "2026-03-01T10:00:00.000Z",
        Some(stats(100, 10, 100, 200)),
        true,
        None,
    );
    stopped.set("usage", usage(2, 250, 15, 150));
    let mut failed = reply(
        "qwen3:8b",
        "2026-03-01T11:00:00.000Z",
        Some(stats(100, 10, 100, 200)),
        false,
        Some("Ollama stopped"),
    );
    failed.set("usage", usage(2, 200, 12, 120));
    one_chat(
        &dir,
        vec![
            Message::user("q", Vec::new()),
            stopped,
            Message::user("q", Vec::new()),
            failed,
        ],
    );
    let r = read_replies(&dir.0.join("chats"));
    let q = &r.models[0];
    assert_eq!(
        (q.replies, q.completed, q.stopped, q.failed, q.counted),
        (2, 0, 1, 1, 2)
    );
    // What they used still counts.
    assert_eq!((q.requests, q.prompt_tokens, q.output_tokens), (4, 450, 27));
}

#[test]
fn an_unreadable_chats_folder_is_reported_not_shown_as_empty() {
    let dir = TempDir::new();
    // A file where the folder should be: it can't be listed.
    fs::create_dir_all(&dir.0).unwrap();
    let chats = dir.0.join("chats");
    fs::write(&chats, "not a folder").unwrap();
    let r = read_replies(&chats);
    assert!(!r.complete);
    let problem = r.problem.unwrap();
    assert!(
        problem.contains("couldn’t open the chats folder"),
        "{problem}"
    );
    assert!(problem.contains("Measure again"), "{problem}");
    assert!(r.models.is_empty());

    // No folder yet is simply nothing saved.
    let r = read_replies(&dir.0.join("missing"));
    assert!(r.complete);
    assert_eq!(r.problem, None);
}

#[test]
fn a_chat_one_byte_over_the_limit_is_skipped_and_counted_never_read() {
    let dir = TempDir::new();
    let store = one_chat(
        &dir,
        vec![
            Message::user("q", Vec::new()),
            reply(
                "qwen3:8b",
                "2026-03-01T10:00:00.000Z",
                Some(stats(5, 5, 5, 5)),
                false,
                None,
            ),
        ],
    );
    // A sparse file: the size is checked before anything is read.
    let big = store.dir().join("ffffffffffffffffffffffff.json");
    fs::File::create(&big)
        .unwrap()
        .set_len(MAX_CHAT_FILE_BYTES + 1)
        .unwrap();
    // Exactly at the limit is still read (and is damaged: it is all zero bytes).
    let at = store.dir().join("eeeeeeeeeeeeeeeeeeeeeeee.json");
    fs::File::create(&at)
        .unwrap()
        .set_len(MAX_CHAT_FILE_BYTES)
        .unwrap();
    let r = read_replies(&dir.0.join("chats"));
    assert_eq!(r.chat_files, 3);
    assert_eq!(
        (r.too_large_files, r.damaged_files, r.unreadable_files),
        (1, 1, 0)
    );
    assert!(!r.complete);
    assert!(r.problem.unwrap().contains("1 over the 32 MB limit"));
    // The readable chat is still counted.
    assert_eq!(r.totals.replies, 1);
    assert_eq!(r.totals.chats, 1);
}

#[test]
fn folders_are_measured_with_their_paths_and_cached_for_a_minute() {
    let dir = TempDir::new();
    fixture(&dir);
    let home = dir.0.join("home");
    let models = home.join(".ollama").join("models").join("blobs");
    fs::create_dir_all(&models).unwrap();
    fs::write(models.join("sha256-1"), vec![0u8; 4096]).unwrap();
    let svc = UsageService::new(
        &crate::paths::AppPaths::under(&dir.0),
        &dir.0.join("logs"),
        Some(home.clone()),
    );
    let u = svc.usage(false, None).unwrap();
    assert_eq!(u["from_cache"], false);
    assert_eq!(u["folders"]["uploads"]["bytes"], 7);
    assert_eq!(u["folders"]["uploads"]["files"], 2);
    assert_eq!(u["folders"]["chats"]["files"], 4);
    assert_eq!(u["folders"]["logs"]["exists"], false);
    assert_eq!(u["folders"]["models"]["bytes"], 4096);
    assert_eq!(u["models_dir_source"], "default");
    assert_eq!(
        u["folders"]["models"]["path"],
        home.join(".ollama").join("models").display().to_string()
    );
    assert_eq!(u["settings_file"]["bytes"], 14);
    assert_eq!(u["replies"]["totals"]["output_tokens"], 232);
    assert_eq!(u["side"], Value::Null);

    // Within a minute the same measurement comes back, even after a change on disk...
    fs::write(dir.0.join("uploads").join("more.txt"), "123").unwrap();
    let again = svc.usage(false, None).unwrap();
    assert_eq!(again["from_cache"], true);
    assert_eq!(again["measured_at"], u["measured_at"]);
    assert_eq!(again["folders"]["uploads"]["bytes"], 7);
    // ...and "Measure again" sees it at once.
    let fresh = svc.usage(true, None).unwrap();
    assert_eq!(fresh["from_cache"], false);
    assert_eq!(fresh["folders"]["uploads"]["bytes"], 10);
}

#[test]
fn a_chosen_models_folder_is_measured_instead_and_bad_paths_are_refused() {
    let dir = TempDir::new();
    fs::create_dir_all(&dir.0).unwrap();
    let mine = dir.0.join("my-models");
    fs::create_dir_all(mine.join("manifests")).unwrap();
    fs::write(mine.join("manifests").join("m"), "abc").unwrap();
    let svc = UsageService::new(
        &crate::paths::AppPaths::under(&dir.0),
        &dir.0.join("logs"),
        None,
    );
    let u = svc.usage(false, Some(&mine.display().to_string())).unwrap();
    assert_eq!(u["models_dir_source"], "chosen");
    assert_eq!(u["folders"]["models"]["bytes"], 3);
    assert_eq!(u["folders"]["models"]["exists"], true);
    let missing = svc
        .usage(false, Some(&dir.0.join("nowhere").display().to_string()))
        .unwrap();
    assert_eq!(missing["folders"]["models"]["exists"], false);
    assert_eq!(missing["folders"]["models"]["bytes"], 0);
    assert_eq!(
        missing["from_cache"], false,
        "another folder is measured anew"
    );
    assert_eq!(
        svc.usage(false, Some("models")).unwrap_err(),
        format!(
            "Use a full folder path, such as {}",
            crate::paths::MODELS_FOLDER_EXAMPLE
        )
    );
    assert_eq!(
        svc.usage(false, Some("  ")).unwrap_err(),
        "Type a folder path"
    );
    // An empty chats folder reads as nothing, not an error.
    assert_eq!(u["replies"]["chat_files"], 0);
    assert_eq!(u["replies"]["models"], json!([]));
}

#[test]
fn open_roots_are_the_app_folders_and_the_measured_models_folder() {
    let dir = TempDir::new();
    fixture(&dir);
    let data = dir.0.join("data");
    let home = dir.0.join("home");
    fs::create_dir_all(&data).unwrap();
    let svc = UsageService::new(
        &crate::paths::AppPaths::under(&data),
        &data.join("logs"),
        Some(home.clone()),
    );
    let default_models = home.join(".ollama").join("models");
    assert_eq!(
        svc.open_roots(),
        vec![data.clone(), data.join("logs"), default_models]
    );
    // A models folder the owner typed in Usage becomes openable once it has been measured.
    let chosen = dir.0.join("D-drive").join("models");
    fs::create_dir_all(&chosen).unwrap();
    let text = chosen.display().to_string();
    assert!(crate::data::folders::allowed_folder(&text, &svc.open_roots()).is_err());
    svc.usage(true, Some(&text)).unwrap();
    assert_eq!(svc.open_roots().last(), Some(&chosen));
    assert!(crate::data::folders::allowed_folder(&text, &svc.open_roots()).is_ok());
    // Anything else in the profile stays closed.
    let documents = home.join("Documents");
    fs::create_dir_all(&documents).unwrap();
    let documents = documents.display().to_string();
    assert!(crate::data::folders::allowed_folder(&documents, &svc.open_roots()).is_err());
}

/// Review 07 G4: a typed network path is refused by its text, before anything touches it
/// (the first access would make Windows connect to that host and sign in to it).
#[test]
fn network_folders_are_refused_before_any_access() {
    let dir = TempDir::new();
    fs::create_dir_all(&dir.0).unwrap();
    let paths = AppPaths::under(&dir.0);
    let settings = Arc::new(SettingsStore::open(&dir.0).unwrap());
    let svc = UsageService::new(&paths, &paths.logs, None).with_settings(Arc::clone(&settings));
    for typed in [
        r"\\localhost\c$",
        r"\\localhost\c$\Users",
        r"\\?\UNC\server\share\models",
        r"\\?\unc\server\share",
        r"\\?\C:\models",
        r"\\.\C:\models",
        r"\\.\pipe\x",
        "//server/share/models",
        r"\/server\share",
        r"/\server\share",
        r"  \\server\share  ",
    ] {
        assert_eq!(
            svc.usage(false, Some(typed)).unwrap_err(),
            NETWORK_FOLDER,
            "{typed}"
        );
        assert_eq!(
            check_folder(typed, "D:\\x").unwrap_err(),
            NETWORK_FOLDER,
            "{typed}"
        );
    }
    // A folder on a local drive is still accepted, and nothing local reads as a network drive.
    assert!(check_folder(&dir.0.display().to_string(), "D:\\x").is_ok());
    assert!(!crate::win_fs::is_network_drive(&dir.0));
    assert!(!crate::win_fs::is_network_drive(std::path::Path::new(
        r"\\server\share"
    )));
    assert!(!crate::win_fs::is_network_drive(std::path::Path::new("x")));
    // A network path written into settings.json by hand (S1b's `modelsFolder`) is never used:
    // the stored value fails the same check, so Usage falls back to Ollama's default.
    settings
        .update(|s| s.set(MODELS_FOLDER_KEY, r"\\server\share\models".to_owned()))
        .unwrap();
    assert_eq!(svc.saved_models_dir(), None);
    let u = svc.usage_saved(true).unwrap();
    assert_eq!(u["models_dir_source"], "default");
    assert!(!u.to_string().contains("server"), "{u}");
}

/// S1b: the models folder comes from `settings.json` (`modelsFolder`), not from the page.
#[test]
fn the_models_folder_saved_in_the_settings_is_the_one_measured() {
    let dir = TempDir::new();
    fs::create_dir_all(&dir.0).unwrap();
    let chosen = dir.0.join("elsewhere");
    fs::create_dir_all(&chosen).unwrap();
    fs::write(chosen.join("blob"), vec![0u8; 100]).unwrap();
    let settings = Arc::new(SettingsStore::open(&dir.0).unwrap());
    let paths = AppPaths::under(&dir.0);
    let svc = UsageService::new(&paths, &paths.logs, None).with_settings(Arc::clone(&settings));
    assert_eq!(svc.saved_models_dir(), None);
    let u = svc.usage_saved(true).unwrap();
    assert_eq!(u["models_dir_source"], "default");

    settings
        .update(|s| s.set(MODELS_FOLDER_KEY, chosen.display().to_string()))
        .unwrap();
    assert_eq!(svc.saved_models_dir(), Some(chosen.display().to_string()));
    let u = svc.usage_saved(true).unwrap();
    assert_eq!(u["models_dir_source"], "chosen");
    assert_eq!(u["folders"]["models"]["path"], chosen.display().to_string());
    assert_eq!(u["folders"]["models"]["bytes"], 100);
    // "Open folder" may show the measured folder.
    assert!(svc.open_roots().contains(&chosen));
}

#[test]
fn a_damaged_chat_file_makes_the_totals_incomplete_and_is_named() {
    let dir = TempDir::new();
    let store = one_chat(
        &dir,
        vec![
            Message::user("q", Vec::new()),
            reply(
                "qwen3:8b",
                "2026-03-01T10:00:00.000Z",
                Some(stats(5, 5, 5, 5)),
                false,
                None,
            ),
        ],
    );
    fs::write(store.dir().join("ffffffffffffffffffffffff.json"), "{broken").unwrap();
    let r = read_replies(&dir.0.join("chats"));
    assert_eq!((r.chat_files, r.damaged_files), (2, 1));
    assert!(!r.complete);
    let problem = r.problem.unwrap();
    assert!(
        problem.contains("1 that Observatory couldn’t read as a chat"),
        "{problem}"
    );
    // The readable chat is still counted, the damaged one is not a chat.
    assert_eq!((r.totals.replies, r.totals.chats), (1, 1));
}

#[test]
fn kept_compaction_summaries_count_as_requests_under_their_model() {
    let dir = TempDir::new();
    let mut m = reply("qwen3:8b", "2026-03-01T10:00:00.000Z", None, false, None);
    m.set("usage", usage(1, 100, 10, 100));
    let store = one_chat(&dir, vec![Message::user("q", Vec::new()), m]);
    let id = store.list().unwrap()[0].id.clone();
    let summary = |model: &str, compaction: Option<(u64, u64)>| {
        let mut o = JsonObject::new();
        o.insert("id", new_message_id());
        o.insert("model", model);
        o.insert("createdAt", "2026-03-02T10:00:00.000Z");
        if let Some((prompt, output)) = compaction {
            let mut c = JsonObject::new();
            c.insert("promptTokens", prompt);
            c.insert("outputTokens", output);
            o.insert("compaction", JsonValue::Object(c));
        }
        JsonValue::Object(o)
    };
    store
        .update(&id, |c| {
            c.set(
                SUMMARIES,
                JsonValue::Array(vec![
                    summary("qwen3:8b", Some((900, 80))),
                    summary("llama3.2:3b", Some((500, 40))),
                    // Written by hand: no request, not counted.
                    summary("", None),
                ]),
            );
            true
        })
        .unwrap();
    let r = read_replies(&dir.0.join("chats"));
    assert!(r.complete);
    let q = r.models.iter().find(|m| m.model == "qwen3:8b").unwrap();
    assert_eq!((q.replies, q.summaries, q.requests), (1, 1, 2));
    assert_eq!((q.prompt_tokens, q.output_tokens), (1000, 90));
    assert_eq!(q.chats, 1);
    let l = r.models.iter().find(|m| m.model == "llama3.2:3b").unwrap();
    assert_eq!((l.replies, l.summaries, l.requests, l.chats), (0, 1, 1, 1));
    assert_eq!((r.totals.summaries, r.totals.requests), (2, 3));
    assert_eq!(r.totals.prompt_tokens, 1500);
    // Speed comes from replies only (summaries save no times).
    assert_eq!(q.tokens_per_sec, Some(100.0));
}

/// Review (2026-12-17): a request Ollama answered without its counts is "not measured", never
/// zero, and each of input, output and time is tracked on its own.
#[test]
fn unmeasured_counts_are_tracked_separately_and_never_read_as_free() {
    let dir = TempDir::new();
    // Two requests answered; the second was stopped mid-stream and sent no counts.
    let mut partial = reply("qwen3:8b", "2026-03-01T10:00:00.000Z", None, true, None);
    let mut u = JsonObject::new();
    for (k, v) in [
        ("requests", 2u64),
        ("streamed", 2),
        ("measured", 1),
        ("inputMeasured", 1),
        ("outputMeasured", 1),
        ("timeMeasured", 0),
        ("promptTokens", 900),
        ("outputTokens", 40),
        ("evalMs", 400),
        ("totalMs", 0),
        ("elapsedMs", 6000),
    ] {
        u.insert(k, v);
    }
    partial.set("usage", JsonValue::Object(u));
    // No counts, and the record says nothing was sent: not an unknown.
    let mut refused = reply(
        "qwen3:8b",
        "2026-03-01T11:00:00.000Z",
        None,
        false,
        Some("x"),
    );
    let mut request = JsonObject::new();
    request.insert("delivery", "notSent");
    refused.set("request", JsonValue::Object(request));
    // Saved before `delivery`: `requestAttempted: false` also means nothing was sent.
    let mut old_refused = reply(
        "qwen3:8b",
        "2026-03-01T11:30:00.000Z",
        None,
        false,
        Some("x"),
    );
    let mut request = JsonObject::new();
    request.insert("requestAttempted", false);
    old_refused.set("request", JsonValue::Object(request));
    // Tried, but Ollama never answered: no counts to add, and said apart.
    let mut unanswered = reply(
        "qwen3:8b",
        "2026-03-01T11:45:00.000Z",
        None,
        false,
        Some("x"),
    );
    let mut request = JsonObject::new();
    request.insert("requestAttempted", true);
    request.insert("delivery", "unconfirmed");
    unanswered.set("request", JsonValue::Object(request));
    // No counts and no delivery saved (older): unknown.
    let unknown = reply("qwen3:8b", "2026-03-01T12:00:00.000Z", None, true, None);
    one_chat(
        &dir,
        vec![
            Message::user("q", Vec::new()),
            partial,
            Message::user("q", Vec::new()),
            refused,
            Message::user("q", Vec::new()),
            old_refused,
            Message::user("q", Vec::new()),
            unanswered,
            Message::user("q", Vec::new()),
            unknown,
        ],
    );
    let r = read_replies(&dir.0.join("chats"));
    let q = &r.models[0];
    assert_eq!(q.requests, 2);
    assert_eq!(
        (q.input_unmeasured, q.output_unmeasured, q.time_unmeasured),
        (1, 1, 2)
    );
    assert_eq!(q.unmeasured_replies, 1);
    assert_eq!(q.unanswered_replies, 1);
    assert_eq!(r.totals.unanswered_replies, 1);
    assert_eq!((q.elapsed_ms, q.elapsed_replies), (6000, 1));
    assert_eq!(r.totals.time_unmeasured, 2);
}

#[test]
fn older_usage_objects_fall_back_to_measured_and_summaries_without_counts_are_unmeasured() {
    let dir = TempDir::new();
    let mut m = reply("qwen3:8b", "2026-03-01T10:00:00.000Z", None, false, None);
    let mut u = JsonObject::new();
    for (k, v) in [
        ("requests", 3u64),
        ("measured", 2),
        ("promptTokens", 100),
        ("outputTokens", 10),
    ] {
        u.insert(k, v);
    }
    m.set("usage", JsonValue::Object(u));
    one_chat(&dir, vec![Message::user("q", Vec::new()), m]);
    let r = read_replies(&dir.0.join("chats"));
    let q = &r.models[0];
    assert_eq!(
        (q.input_unmeasured, q.output_unmeasured, q.time_unmeasured),
        (1, 1, 1)
    );
    assert_eq!(q.elapsed_replies, 0);
}

/// Review (2026-12-17): the chat count is the chats actually read, so skipped files (and a
/// failed folder entry, which is never a chat file) can't push it below zero.
#[test]
fn the_chat_count_is_the_chats_read_not_files_minus_skipped() {
    let dir = TempDir::new();
    one_chat(&dir, vec![Message::user("q", Vec::new())]);
    let chats = dir.0.join("chats");
    fs::write(
        chats.join(format!("{}.json", "b".repeat(24))),
        b"{ not json",
    )
    .unwrap();
    let r = read_replies(&chats);
    assert!(!r.complete);
    assert_eq!(r.damaged_files, 1);
    assert_eq!(r.totals.chats, 1);
    // Neutral wording on every system.
    let problem = r.problem.unwrap();
    assert!(!problem.contains("Windows"), "{problem}");
}

/// Final review F9: two requests wrote 50 tokens each; only one sent a writing time (1 s). The
/// speed is 50 tokens a second from that request alone, never 100 tokens over its one second,
/// and the other request is counted as left out. An older reply whose several requests can't
/// be paired makes the speed approximate.
#[test]
fn speed_pairs_each_requests_output_with_its_own_writing_time() {
    let usage = |pairs: &[(&str, u64)]| {
        let mut u = JsonObject::new();
        for (k, v) in pairs {
            u.insert(*k, *v);
        }
        JsonValue::Object(u)
    };
    let dir = TempDir::new();
    let mut paired = reply("qwen3:8b", "2026-03-01T10:00:00.000Z", None, false, None);
    paired.set(
        "usage",
        usage(&[
            ("requests", 2),
            ("streamed", 2),
            ("measured", 2),
            ("inputMeasured", 2),
            ("outputMeasured", 2),
            ("timeMeasured", 2),
            ("evalMeasured", 1),
            ("outputTokens", 100),
            ("evalMs", 1000),
            ("totalMs", 2700),
            ("decodeTokens", 50),
            ("decodeMs", 1000),
            ("decodeUnpaired", 1),
        ]),
    );
    one_chat(&dir, vec![Message::user("q", Vec::new()), paired]);
    let r = read_replies(&dir.0.join("chats"));
    let q = &r.models[0];
    assert_eq!(q.tokens_per_sec, Some(50.0));
    assert_eq!((q.speed_left_out, q.speed_approximate), (1, 0));
    assert_eq!((q.eval_unmeasured, q.time_unmeasured), (1, 0));

    // Saved before pairing: two requests, totals only.
    let dir = TempDir::new();
    let mut older = reply("qwen3:8b", "2026-03-01T10:00:00.000Z", None, false, None);
    older.set(
        "usage",
        usage(&[
            ("requests", 2),
            ("streamed", 2),
            ("measured", 2),
            ("timeMeasured", 2),
            ("outputTokens", 100),
            ("evalMs", 1000),
            ("totalMs", 2700),
        ]),
    );
    one_chat(&dir, vec![Message::user("q", Vec::new()), older]);
    let r = read_replies(&dir.0.join("chats"));
    let q = &r.models[0];
    assert_eq!(q.tokens_per_sec, Some(100.0));
    assert_eq!((q.speed_left_out, q.speed_approximate), (0, 1));
    assert_eq!(r.totals.speed_approximate, 1);
}

/// A file can hold any number: the totals stop at the largest one instead of failing.
#[test]
fn absurd_counts_in_a_file_never_break_the_totals() {
    let dir = TempDir::new();
    let store = ChatStore::open(&dir.0).unwrap();
    for _ in 0..2 {
        let chat = store.create("m").unwrap();
        store
            .update(chat.id(), |c| {
                for _ in 0..2 {
                    c.messages_mut().push(reply(
                        "m",
                        "2026-03-01T10:00:00.000Z",
                        Some(stats(u64::MAX, u64::MAX, u64::MAX, u64::MAX)),
                        false,
                        None,
                    ));
                }
                true
            })
            .unwrap();
    }
    let totals = read_replies(&dir.0.join("chats")).totals;
    assert_eq!(totals.completed, 4);
    assert_eq!(
        (totals.prompt_tokens, totals.output_tokens),
        (u64::MAX, u64::MAX)
    );
    assert_eq!((totals.eval_ms, totals.total_ms), (u64::MAX, u64::MAX));
}
