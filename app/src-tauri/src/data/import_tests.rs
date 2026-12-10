//! Import from a fixture LOCAL data folder (never LOCAL's real one): copy, skip existing,
//! damaged files, settings merge rules, idempotence, and that the source is never touched.

use super::*;
use crate::test_support::TempDir;
use std::time::SystemTime;

const CHAT_A: &str = "a1a1a1a1a1a1a1a1a1a1a1a1";
const CHAT_B: &str = "b2b2b2b2b2b2b2b2b2b2b2b2";
const CHAT_HERE: &str = "c3c3c3c3c3c3c3c3c3c3c3c3";
const UP_SENT: &str = "d4d4d4d4d4d4d4d4d4d4d4d4";
const UP_DRAFT: &str = "e5e5e5e5e5e5e5e5e5e5e5e5";

fn chat_text(id: &str, title: &str) -> String {
    format!(
        "{{\n  \"version\": 1,\n  \"id\": \"{id}\",\n  \"title\": \"{title}\",\n  \"titleSetByUser\": false,\n  \
         \"model\": \"qwen3:8b\",\n  \"createdAt\": \"2026-02-01T00:00:00.000Z\",\n  \
         \"updatedAt\": \"2026-02-01T00:00:00.000Z\",\n  \"messages\": []\n}}"
    )
}

fn upload_meta(id: &str, chat: &str) -> String {
    format!(
        "{{\n  \"version\": 1,\n  \"id\": \"{id}\",\n  \"name\": \"notes.txt\",\n  \"kind\": \"text\",\n  \
         \"format\": \"text\",\n  \"mime\": \"text/plain\",\n  \"size\": 5,\n  \"text\": \"hello\",\n  \
         \"truncated\": false,\n  \"pages\": null,\n  \"width\": null,\n  \"height\": null,\n  \
         \"createdAt\": \"2026-02-01T00:00:00.000Z\",\n  \"chatId\": {chat}\n}}"
    )
}

/// A LOCAL data folder: two chats, one already here, a damaged one; a sent upload, an unsent
/// one and a damaged one; and LOCAL's settings.
fn local_fixture(root: &Path) -> PathBuf {
    let src = root.join("LOCAL").join("app").join("data");
    let chats = src.join("chats");
    let uploads = src.join("uploads");
    fs::create_dir_all(&chats).unwrap();
    fs::create_dir_all(&uploads).unwrap();
    fs::write(
        chats.join(format!("{CHAT_A}.json")),
        chat_text(CHAT_A, "From LOCAL A"),
    )
    .unwrap();
    fs::write(
        chats.join(format!("{CHAT_B}.json")),
        chat_text(CHAT_B, "From LOCAL B"),
    )
    .unwrap();
    fs::write(
        chats.join(format!("{CHAT_HERE}.json")),
        chat_text(CHAT_HERE, "LOCAL copy"),
    )
    .unwrap();
    fs::write(chats.join("ffffffffffffffffffffffff.json"), "{broken").unwrap();
    fs::write(uploads.join(format!("{UP_SENT}.txt")), "hello").unwrap();
    fs::write(
        uploads.join(format!("{UP_SENT}.json")),
        upload_meta(UP_SENT, &format!("\"{CHAT_A}\"")),
    )
    .unwrap();
    fs::write(uploads.join(format!("{UP_DRAFT}.txt")), "hello").unwrap();
    fs::write(
        uploads.join(format!("{UP_DRAFT}.json")),
        upload_meta(UP_DRAFT, "null"),
    )
    .unwrap();
    fs::write(uploads.join("999999999999999999999999.json"), "{nope").unwrap();
    fs::write(
        src.join("settings.json"),
        r#"{
  "version": 1,
  "theme": "dark",
  "systemPrompt": "Be brief. SECRET-PROMPT",
  "showReasoning": true,
  "model": "qwen3:8b",
  "perModel": {
    "qwen3:8b": { "think": true, "options": { "temperature": 0.5, "bogus": 3 } },
    "llama3.2:3b": { "options": { "num_ctx": 4096 } },
    "../bad": { "think": true }
  },
  "maxLookups": "ten",
  "localOnlyKey": 1
}"#,
    )
    .unwrap();
    src
}

/// Every file under `dir` with its bytes and modification time.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>, SystemTime)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            let meta = e.metadata().unwrap();
            if meta.is_dir() {
                stack.push(e.path());
            } else {
                out.push((
                    e.path().display().to_string(),
                    fs::read(e.path()).unwrap(),
                    meta.modified().unwrap(),
                ));
            }
        }
    }
    out.sort();
    out
}

struct Setup {
    _tmp: TempDir,
    data: PathBuf,
    source: PathBuf,
    settings: Arc<SettingsStore>,
    svc: ImportService,
}

fn setup() -> Setup {
    let tmp = TempDir::new();
    let source = local_fixture(&tmp.0);
    let data = tmp.0.join("observatory");
    let settings = Arc::new(SettingsStore::open(&data).unwrap());
    // Observatory already has one of the chats, and its own theme and instructions.
    let chats = data.join("chats");
    fs::create_dir_all(&chats).unwrap();
    fs::write(
        chats.join(format!("{CHAT_HERE}.json")),
        chat_text(CHAT_HERE, "Mine"),
    )
    .unwrap();
    settings
        .update(|s| {
            s.set("theme", "light");
            s.set("systemPrompt", "My own words");
        })
        .unwrap();
    let svc = ImportService::new(&data, Arc::clone(&settings)).unwrap();
    Setup {
        _tmp: tmp,
        data,
        source,
        settings,
        svc,
    }
}

fn path(p: &Path) -> String {
    p.display().to_string()
}

fn action_of<'a>(report: &'a Value, key: &str) -> &'a str {
    report["settings"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["key"] == key)
        .unwrap_or_else(|| panic!("no change for {key}"))["action"]
        .as_str()
        .unwrap()
}

#[test]
fn a_dry_run_reports_counts_and_conflicts_and_writes_nothing() {
    let s = setup();
    let before_source = snapshot(&s.source);
    let before_here = snapshot(&s.data);
    let r = s
        .svc
        .preview(&path(&s.source), Winner::Observatory)
        .unwrap();
    assert_eq!(r["dry_run"], true);
    assert_eq!(
        r["chats"]["imported"],
        json!([format!("{CHAT_A}.json"), format!("{CHAT_B}.json")])
    );
    assert_eq!(r["chats"]["existing"], json!([format!("{CHAT_HERE}.json")]));
    assert_eq!(
        r["chats"]["damaged"][0]["file"],
        "ffffffffffffffffffffffff.json"
    );
    assert_eq!(r["uploads"]["imported"], json!([UP_SENT]));
    assert_eq!(r["uploads"]["unsent"], json!([UP_DRAFT]));
    assert_eq!(r["uploads"]["damaged"].as_array().unwrap().len(), 1);
    assert_eq!(r["uploads"]["bytes"], 5);
    // Settings: theme and instructions changed in both apps are conflicts kept here; the rest
    // is still at its default here and comes from LOCAL.
    assert_eq!(action_of(&r, "theme"), "keep");
    assert_eq!(action_of(&r, "systemPrompt"), "keep");
    assert_eq!(action_of(&r, "showReasoning"), "import");
    assert_eq!(action_of(&r, "model"), "import");
    assert_eq!(action_of(&r, "perModel.qwen3:8b"), "import");
    assert_eq!(action_of(&r, "perModel.llama3.2:3b"), "import");
    assert_eq!(action_of(&r, "perModel.../bad"), "skip");
    assert_eq!(action_of(&r, "maxLookups"), "skip");
    let theme = &r["settings"]["changes"].as_array().unwrap()[0];
    assert_eq!(theme["detail"], "LOCAL: dark · here: light");
    // Security review 2026-12-09: the start of LOCAL's prompt is shown in the report, so the
    // owner sees what the model would be told (the log still never has it; see below).
    let prompt = r["settings"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["key"] == "systemPrompt")
        .unwrap();
    assert!(
        prompt["detail"]
            .as_str()
            .unwrap()
            .ends_with("LOCAL's text begins: “Be brief. SECRET-PROMPT”")
    );
    assert_eq!(r["totals"]["imported"], 2 + 1 + 4);
    assert_eq!(r["settings"]["written"], false);
    assert_eq!(snapshot(&s.source), before_source);
    assert_eq!(
        snapshot(&s.data),
        before_here,
        "a dry run writes nothing here"
    );
}

#[test]
fn import_copies_merges_is_idempotent_and_never_touches_the_source() {
    let s = setup();
    let log_dir = TempDir::new();
    let log = crate::applog::Logger::open(&log_dir.0).unwrap();
    let svc = ImportService::new(&s.data, Arc::clone(&s.settings))
        .unwrap()
        .with_logger(Arc::clone(&log));
    let before_source = snapshot(&s.source);

    let r = svc.run(&path(&s.source), Winner::Observatory).unwrap();
    assert_eq!(r["dry_run"], false);
    assert_eq!(r["chats"]["imported"].as_array().unwrap().len(), 2);
    assert_eq!(r["uploads"]["imported"], json!([UP_SENT]));
    assert_eq!(r["settings"]["written"], true);
    // Chats and uploads are byte-for-byte copies; the chat that was here is kept.
    for name in [
        format!("chats/{CHAT_A}.json"),
        format!("uploads/{UP_SENT}.json"),
        format!("uploads/{UP_SENT}.txt"),
    ] {
        assert_eq!(
            fs::read(s.data.join(&name)).unwrap(),
            fs::read(s.source.join(&name)).unwrap(),
            "{name}"
        );
    }
    assert_eq!(
        fs::read_to_string(s.data.join("chats").join(format!("{CHAT_HERE}.json"))).unwrap(),
        chat_text(CHAT_HERE, "Mine")
    );
    assert!(
        !s.data
            .join("uploads")
            .join(format!("{UP_DRAFT}.json"))
            .exists()
    );
    // Settings: conflicts kept, defaults filled from LOCAL, unknown option dropped.
    let here = s.settings.get().unwrap();
    assert_eq!(here.theme(), "light");
    assert_eq!(here.system_prompt(), "My own words");
    assert!(here.show_reasoning());
    assert_eq!(here.model(), "qwen3:8b");
    let qwen = here.model_prefs("qwen3:8b");
    assert!(qwen.think);
    assert_eq!(qwen.options.get("temperature"), Some(&JsonValue::from(0.5)));
    assert_eq!(qwen.options.get("bogus"), None);
    assert!(here.per_model().get("../bad").is_none());
    assert_eq!(here.max_lookups(), 20);
    assert_eq!(
        here.get("localOnlyKey"),
        None,
        "only LOCAL's own keys are read"
    );
    assert_eq!(
        snapshot(&s.source),
        before_source,
        "LOCAL's folder is unchanged"
    );

    // Idempotent: a second run imports nothing and does not even rewrite the settings.
    let after_first = snapshot(&s.data);
    let again = svc.run(&path(&s.source), Winner::Observatory).unwrap();
    assert_eq!(again["totals"]["imported"], 0);
    assert_eq!(again["chats"]["imported"], json!([]));
    assert_eq!(again["chats"]["existing"].as_array().unwrap().len(), 3);
    assert_eq!(again["uploads"]["existing"], json!([UP_SENT]));
    assert_eq!(again["settings"]["written"], false);
    assert_eq!(action_of(&again, "showReasoning"), "same");
    assert_eq!(action_of(&again, "theme"), "keep");
    assert_eq!(snapshot(&s.data), after_first, "nothing here changed");
    assert_eq!(snapshot(&s.source), before_source);

    // The log has counts and the folder, never content.
    let text = fs::read_to_string(log.file(0)).unwrap();
    assert!(text.contains("INFO import from LOCAL run: source="));
    assert!(text.contains("chats_imported=2 chats_existing=1 chats_damaged=1"));
    assert!(text.contains("chats_imported=0 chats_existing=3 chats_damaged=1"));
    assert!(!text.contains("SECRET-PROMPT") && !text.contains("From LOCAL A"));
}

#[test]
fn use_locals_takes_locals_value_for_conflicts() {
    let s = setup();
    let r = s.svc.run(&path(&s.source), Winner::Local).unwrap();
    assert_eq!(action_of(&r, "theme"), "use-local");
    let here = s.settings.get().unwrap();
    assert_eq!(here.theme(), "dark");
    assert_eq!(here.system_prompt(), "Be brief. SECRET-PROMPT");
    // Then everything is the same: nothing more to do.
    let again = s.svc.run(&path(&s.source), Winner::Local).unwrap();
    assert_eq!(again["totals"]["imported"], 0);
    assert_eq!(action_of(&again, "theme"), "same");
}

#[test]
fn damaged_or_missing_parts_are_reported_and_the_rest_still_imports() {
    let s = setup();
    fs::write(s.source.join("settings.json"), "{ not json").unwrap();
    fs::remove_dir_all(s.source.join("uploads")).unwrap();
    let r = s.svc.run(&path(&s.source), Winner::Observatory).unwrap();
    assert!(
        r["settings"]["error"]
            .as_str()
            .unwrap()
            .starts_with("damaged: not valid JSON")
    );
    assert_eq!(r["settings"]["changes"], json!([]));
    assert_eq!(r["uploads"]["found"], false);
    assert_eq!(r["chats"]["imported"].as_array().unwrap().len(), 2);
    assert_eq!(s.settings.get().unwrap().theme(), "light");
}

#[test]
fn only_a_real_local_folder_is_accepted() {
    let s = setup();
    let err = |p: &str| s.svc.preview(p, Winner::Observatory).unwrap_err();
    assert_eq!(err(""), "Type a folder path");
    assert_eq!(
        err("data"),
        format!("Use a full folder path, such as {LOCAL_DEFAULT_DATA_DIR}")
    );
    assert_eq!(
        err(&path(&s.source.join("nowhere"))),
        "That folder does not exist"
    );
    assert_eq!(
        err(&path(&s.source.join("settings.json"))),
        "That is a file, not a folder"
    );
    assert_eq!(
        err(&path(&s.data)),
        "That is Observatory's own data folder. Choose LOCAL's data folder."
    );
    let empty = s.source.join("chats").join("..").join("..");
    assert!(err(&path(&empty)).starts_with("No LOCAL data in that folder"));
    assert_eq!(
        Winner::parse("both").unwrap_err(),
        "Choose which settings win: observatory or local"
    );
    // `default_path` is not called here: tests never look at LOCAL's real folder, not even
    // whether it exists.
}

// ---- S3: smart import (D11) ------------------------------------------------------------------

const S_NEW: &str = "101010101010101010101010";
const S_SAME: &str = "202020202020202020202020";
const S_GREW: &str = "303030303030303030303030";
const S_SPLIT: &str = "404040404040404040404040";
const UP_NEW: &str = "505050505050505050505050";
const UP_SPLIT: &str = "606060606060606060606060";

/// A chat whose messages are (id, text, attached upload).
fn smart_chat(id: &str, title: &str, messages: &[(&str, &str, Option<&str>)]) -> String {
    let list: Vec<String> = messages
        .iter()
        .map(|(mid, text, att)| {
            let att = att.map_or(String::new(), |a| {
                format!(",\n      \"attachments\": [{{ \"id\": \"{a}\", \"name\": \"notes.txt\", \"kind\": \"text\" }}]")
            });
            format!("    {{\n      \"id\": \"{mid}\",\n      \"role\": \"user\",\n      \"content\": \"{text}\",\n      \"createdAt\": \"2026-02-01T00:00:00.000Z\"{att}\n    }}")
        })
        .collect();
    format!(
        "{{\n  \"version\": 1,\n  \"id\": \"{id}\",\n  \"title\": \"{title}\",\n  \"titleSetByUser\": false,\n  \
         \"model\": \"qwen3:8b\",\n  \"createdAt\": \"2026-02-01T00:00:00.000Z\",\n  \
         \"updatedAt\": \"2026-02-01T00:00:00.000Z\",\n  \"messages\": [\n{}\n  ]\n}}",
        list.join(",\n")
    )
}

struct Smart {
    tmp: TempDir,
    source: PathBuf,
    data: PathBuf,
    chats: Arc<ChatStore>,
    uploads: Arc<UploadStore>,
    svc: ImportService,
}

/// LOCAL has: a new chat (with a file), one identical to ours, one that grew since, one that
/// went another way, and a damaged one. Observatory has the three shared ones. The service backs
/// up first, as in the app.
fn smart() -> Smart {
    let tmp = TempDir::new();
    let src = tmp.0.join("LOCAL").join("app").join("data");
    let lc = src.join("chats");
    let lu = src.join("uploads");
    fs::create_dir_all(&lc).unwrap();
    fs::create_dir_all(&lu).unwrap();
    let w = |p: PathBuf, t: String| fs::write(p, t).unwrap();
    w(
        lc.join(format!("{S_NEW}.json")),
        smart_chat(S_NEW, "New one", &[("n1", "hi", Some(UP_NEW))]),
    );
    w(
        lc.join(format!("{S_SAME}.json")),
        smart_chat(S_SAME, "Same", &[("s1", "a", None)]),
    );
    w(
        lc.join(format!("{S_GREW}.json")),
        smart_chat(S_GREW, "Grew", &[("g1", "a", None), ("g2", "b", None)]),
    );
    w(
        lc.join(format!("{S_SPLIT}.json")),
        smart_chat(
            S_SPLIT,
            "Split",
            &[("p1", "a", None), ("p2", "LOCAL's way", Some(UP_SPLIT))],
        ),
    );
    w(
        lc.join("ffffffffffffffffffffffff.json"),
        "{broken".to_owned(),
    );
    for (id, chat) in [(UP_NEW, S_NEW), (UP_SPLIT, S_SPLIT)] {
        w(lu.join(format!("{id}.txt")), "hello".to_owned());
        w(
            lu.join(format!("{id}.json")),
            upload_meta(id, &format!("\"{chat}\"")),
        );
    }

    let data = tmp.0.join("observatory");
    let oc = data.join("chats");
    fs::create_dir_all(&oc).unwrap();
    w(
        oc.join(format!("{S_SAME}.json")),
        smart_chat(S_SAME, "Same", &[("s1", "a", None)]),
    );
    w(
        oc.join(format!("{S_GREW}.json")),
        smart_chat(S_GREW, "Grew", &[("g1", "a", None)]),
    );
    w(
        oc.join(format!("{S_SPLIT}.json")),
        smart_chat(
            S_SPLIT,
            "Split",
            &[("p1", "a", None), ("p2", "Observatory's way", None)],
        ),
    );

    let paths = crate::paths::AppPaths::under(&data);
    let settings = Arc::new(SettingsStore::open(&data).unwrap());
    let chats = Arc::new(ChatStore::open(&data).unwrap());
    let uploads = Arc::new(UploadStore::new(&data));
    let stores = crate::data::safety::Stores {
        chats: chats.clone(),
        uploads: uploads.clone(),
        settings: settings.clone(),
        skills: Arc::new(crate::skills::store::SkillStore::new(paths.skills.clone())),
        audit: Arc::new(crate::skills::session::SkillAudit::new(&paths)),
        trash: Arc::new(crate::data::trash::Trash::new(paths.trash.clone())),
    };
    let safety = Arc::new(crate::data::safety::Safety::new(
        &paths,
        stores,
        Arc::new(crate::data::picker::NoPicker),
        Arc::new(crate::data::picker::ChosenFolders::default()),
    ));
    let svc = ImportService::new(&data, settings)
        .unwrap()
        .with_stores(chats.clone(), uploads.clone())
        .with_safety(safety);
    Smart {
        tmp,
        source: src,
        data,
        chats,
        uploads,
        svc,
    }
}

fn ids_of(list: &Value, key: &str) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|v| v[key].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The chats here that are not the shared ones: the copies.
fn copies(s: &Smart) -> Vec<observatory_chats::Chat> {
    s.chats
        .ids()
        .unwrap()
        .into_iter()
        .filter(|id| ![S_NEW, S_SAME, S_GREW, S_SPLIT].contains(&id.as_str()))
        .map(|id| s.chats.get(&id).unwrap().unwrap())
        .collect()
}

fn backups(s: &Smart) -> Vec<String> {
    fs::read_dir(s.data.join("backups"))
        .map(|es| {
            es.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn smart_import_sorts_every_chat_and_never_duplicates_on_repeat() {
    let s = smart();
    let source_before = snapshot(&s.source);
    let preview = s
        .svc
        .preview(&path(&s.source), Winner::Observatory)
        .unwrap();
    let c = &preview["chats"];
    assert_eq!(ids_of(&c["new"], "file"), [format!("{S_NEW}.json")]);
    assert_eq!(ids_of(&c["identical"], "file"), [format!("{S_SAME}.json")]);
    assert_eq!(ids_of(&c["appended"], "file"), [format!("{S_GREW}.json")]);
    assert_eq!(c["appended"][0]["messages"], 1);
    assert_eq!(ids_of(&c["copies"], "file"), [format!("{S_SPLIT}.json")]);
    assert_eq!(c["copies"][0]["as"], "Split (from LOCAL)");
    assert_eq!(
        ids_of(&c["damaged"], "file"),
        ["ffffffffffffffffffffffff.json"]
    );
    assert!(preview["backup"].is_null(), "a preview backs nothing up");
    assert!(
        backups(&s).is_empty() && copies(&s).is_empty(),
        "a preview writes nothing"
    );

    let r = s.svc.run(&path(&s.source), Winner::Observatory).unwrap();
    assert_eq!(r["cancelled"], false);
    let backup_name = r["backup"]
        .as_str()
        .expect("a backup was taken first")
        .to_owned();
    assert!(backup_name.starts_with("pre-import-"));
    let bdir = s.data.join("backups").join(&backup_name);
    let checked = crate::data::backup::check(&bdir, &Default::default()).unwrap();
    assert!(
        checked
            .manifest
            .files
            .iter()
            .any(|f| f.path == format!("chats/{S_SPLIT}.json")),
        "the state from before"
    );
    assert!(
        !checked
            .manifest
            .files
            .iter()
            .any(|f| f.path == format!("chats/{S_NEW}.json"))
    );

    // New: byte for byte, with its file.
    assert_eq!(
        s.chats.raw_bytes(S_NEW).unwrap().unwrap(),
        fs::read(s.source.join("chats").join(format!("{S_NEW}.json"))).unwrap()
    );
    assert!(s.uploads.has(UP_NEW));
    // Grew: LOCAL's newer message added, with where it came from.
    let grew = s.chats.get(S_GREW).unwrap().unwrap();
    assert_eq!(grew.messages().len(), 2);
    let from = grew.get("importedFrom").unwrap().as_object().unwrap();
    assert_eq!(
        from.get("app")
            .and_then(observatory_chats::JsonValue::as_str),
        Some("LOCAL")
    );
    assert_eq!(
        from.get("id")
            .and_then(observatory_chats::JsonValue::as_str),
        Some(S_GREW)
    );
    assert!(
        from.get("fingerprint")
            .and_then(observatory_chats::JsonValue::as_str)
            .unwrap()
            .starts_with("sha256:")
    );
    assert_eq!(grew.version(), Some(1), "still a LOCAL v1 file");
    // Split: ours untouched, LOCAL's as a separate copy with its own copy of the file.
    let ours = s.chats.get(S_SPLIT).unwrap().unwrap();
    assert_eq!(
        ours.messages()[1]
            .fields()
            .get("content")
            .and_then(observatory_chats::JsonValue::as_str),
        Some("Observatory's way")
    );
    assert!(ours.get("importedFrom").is_none());
    let cs = copies(&s);
    assert_eq!(cs.len(), 1);
    let copy = &cs[0];
    assert_eq!(copy.title(), "Split (from LOCAL)");
    assert_eq!(copy.messages().len(), 2);
    let att = copy.messages()[1].attachments()[0]
        .as_object()
        .unwrap()
        .get("id")
        .and_then(observatory_chats::JsonValue::as_str)
        .unwrap()
        .to_owned();
    assert_ne!(att, UP_SPLIT, "the copy has its own file");
    let up = s.uploads.get(&att).unwrap().unwrap();
    assert_eq!(up.chat_id(), Some(copy.id()));
    assert_eq!(s.uploads.read_bytes(&up).unwrap(), b"hello");
    assert_eq!(r["uploads"]["copies"][0]["as"], att);

    // Again: nothing new at all, and no backup is needed.
    let here = snapshot(&s.data.join("chats"));
    let again = s.svc.run(&path(&s.source), Winner::Observatory).unwrap();
    assert_eq!(again["chats"]["new"], json!([]));
    assert_eq!(again["chats"]["appended"], json!([]));
    assert_eq!(again["chats"]["copies"], json!([]));
    assert_eq!(again["chats"]["identical"].as_array().unwrap().len(), 4);
    assert!(again["backup"].is_null());
    assert_eq!(snapshot(&s.data.join("chats")), here);
    assert_eq!(copies(&s).len(), 1);

    // LOCAL goes on in the split chat: the new message goes into the copy, not a second copy.
    let lsplit = s.source.join("chats").join(format!("{S_SPLIT}.json"));
    const UP_MORE: &str = "707070707070707070707070";
    let lu = s.source.join("uploads");
    fs::write(lu.join(format!("{UP_MORE}.txt")), "hello").unwrap();
    fs::write(
        lu.join(format!("{UP_MORE}.json")),
        upload_meta(UP_MORE, &format!("\"{S_SPLIT}\"")),
    )
    .unwrap();
    fs::write(
        &lsplit,
        smart_chat(
            S_SPLIT,
            "Split",
            &[
                ("p1", "a", None),
                ("p2", "LOCAL's way", Some(UP_SPLIT)),
                ("p3", "more", Some(UP_MORE)),
            ],
        ),
    )
    .unwrap();
    let third = s.svc.run(&path(&s.source), Winner::Observatory).unwrap();
    assert_eq!(third["chats"]["appended"][0]["into"], copy.id());
    assert_eq!(third["chats"]["appended"][0]["copy"], true);
    let cs = copies(&s);
    assert_eq!(cs.len(), 1);
    assert_eq!(cs[0].messages().len(), 3);
    let more = cs[0].messages()[2].attachments()[0]
        .as_object()
        .unwrap()
        .get("id")
        .and_then(observatory_chats::JsonValue::as_str)
        .unwrap()
        .to_owned();
    assert_ne!(
        more, UP_MORE,
        "the copy's new message has the copy's own file"
    );
    assert_eq!(
        s.uploads.get(&more).unwrap().unwrap().chat_id(),
        Some(cs[0].id())
    );
    // A fourth run finds nothing new.
    let fourth = s.svc.run(&path(&s.source), Winner::Observatory).unwrap();
    assert_eq!(fourth["chats"]["appended"], json!([]));
    assert_eq!(fourth["chats"]["copies"], json!([]));
    fs::remove_file(lu.join(format!("{UP_MORE}.txt"))).unwrap();
    fs::remove_file(lu.join(format!("{UP_MORE}.json"))).unwrap();
    // And LOCAL was only ever read (the one change above was the test's own).
    fs::write(
        &lsplit,
        smart_chat(
            S_SPLIT,
            "Split",
            &[("p1", "a", None), ("p2", "LOCAL's way", Some(UP_SPLIT))],
        ),
    )
    .unwrap();
    let after: Vec<_> = snapshot(&s.source)
        .into_iter()
        .map(|(p, b, _)| (p, b))
        .collect();
    let before: Vec<_> = source_before
        .iter()
        .map(|(p, b, _)| (p.clone(), b.clone()))
        .collect();
    assert_eq!(after, before);
}

#[test]
fn smart_import_never_writes_to_local() {
    let s = smart();
    let before = snapshot(&s.source);
    s.svc.preview(&path(&s.source), Winner::Local).unwrap();
    s.svc.run(&path(&s.source), Winner::Local).unwrap();
    s.svc.run(&path(&s.source), Winner::Local).unwrap();
    assert_eq!(snapshot(&s.source), before, "bytes and modification times");
}

#[test]
fn progress_is_reported_and_cancel_leaves_every_chat_whole() {
    let s = smart();
    let mut events = Vec::new();
    let r = s
        .svc
        .run_with(&path(&s.source), Winner::Observatory, &mut |e| {
            events.push(e)
        })
        .unwrap();
    assert_eq!(r["cancelled"], false);
    assert_eq!(events[0]["phase"], "backup");
    let chats: Vec<&Value> = events.iter().filter(|e| e["phase"] == "chats").collect();
    assert_eq!(chats.len(), 5, "one per chat file");
    let total = chats[0]["total"].as_u64().unwrap();
    let mut last = 0;
    for e in events.iter().filter(|e| e["phase"] != "backup") {
        let done = e["done"].as_u64().unwrap();
        assert!(done >= last && done <= total, "{e}");
        last = done;
    }

    // Cancelled after the first chat.
    let s = smart();
    let svc = &s.svc;
    let mut n = 0;
    let r = svc
        .run_with(&path(&s.source), Winner::Observatory, &mut |e| {
            if e["phase"] == "chats" {
                n += 1;
                if n == 1 {
                    assert!(svc.cancel(), "an import is running");
                }
            }
        })
        .unwrap();
    assert_eq!(r["cancelled"], true);
    assert!(
        r["chats"]["notDone"].as_u64().unwrap() >= 3,
        "{}",
        r["chats"]
    );
    assert_eq!(r["settings"]["written"], false);
    // Every chat here is whole, and every file it attaches is here.
    for id in s.chats.ids().unwrap() {
        let chat = s.chats.get(&id).unwrap().unwrap();
        for m in chat.messages() {
            for a in m.attachments() {
                let aid = a
                    .as_object()
                    .unwrap()
                    .get("id")
                    .and_then(observatory_chats::JsonValue::as_str)
                    .unwrap();
                assert!(s.uploads.has(aid), "{id} attaches {aid}");
            }
        }
    }
    assert!(!svc.cancel(), "nothing running any more");
    // The rest comes in on the next run, still without duplicates.
    let r = svc.run(&path(&s.source), Winner::Observatory).unwrap();
    assert_eq!(r["cancelled"], false);
    assert_eq!(copies(&s).len(), 1);
    let _ = &s.tmp;
}

/// Review 07 G4: the LOCAL folder box refuses network paths by their text, so no SMB
/// connection (and no NTLM sign-in) is ever attempted from an import.
#[test]
fn a_network_folder_is_refused_for_import() {
    let s = setup();
    for typed in [
        r"\\localhost\c$\AI\LOCAL\app\data",
        r"\\?\UNC\server\share\data",
        "//server/share/data",
        r"\\.\C:\data",
    ] {
        assert_eq!(
            s.svc.preview(typed, Winner::Observatory).unwrap_err(),
            crate::data::usage::NETWORK_FOLDER,
            "{typed}"
        );
        assert_eq!(
            s.svc.run(typed, Winner::Observatory).unwrap_err(),
            crate::data::usage::NETWORK_FOLDER,
            "{typed}"
        );
    }
}
