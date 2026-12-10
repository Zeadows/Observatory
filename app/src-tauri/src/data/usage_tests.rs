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
