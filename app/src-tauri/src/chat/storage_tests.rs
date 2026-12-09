//! S1a through the chat service: a chat from a newer version opens read-only and is never
//! rewritten, damaged chat files are listed and moved aside (never deleted), and the start-up
//! clean-up removes what interrupted saves left. Temporary folders and synthetic data only.

use crate::chat::bridge::startup_cleanup;
use crate::chat::service::ChatService;
use crate::test_support::{FakeOllama, TempDir, json_reply, show_reply};
use observatory_chats::{ChatStore, SettingsStore};
use observatory_ollama::OllamaClient;
use serde_json::{Value, json};
use std::fs;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

const ID: &str = "a1b2c3d4e5f60718293a4b5c";

fn service(data: &TempDir) -> (FakeOllama, Arc<ChatService>) {
    let fake = FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let svc = Arc::new(ChatService::new(
        ChatStore::open(&data.0).unwrap(),
        Arc::new(SettingsStore::open(&data.0).unwrap()),
        OllamaClient::new(fake.addr).unwrap(),
        observatory_ollama::StreamConfig::default(),
    ));
    (fake, svc)
}

fn newer_chat() -> String {
    format!(
        "{{\n  \"version\": 2,\n  \"id\": \"{ID}\",\n  \"title\": \"From a newer Observatory\",\n  \"titleSetByUser\": true,\n  \"model\": \"qwen3:8b\",\n  \"createdAt\": \"2026-01-01T00:00:00.000Z\",\n  \"updatedAt\": \"2026-01-02T00:00:00.000Z\",\n  \"messages\": [\n    {{\n      \"id\": \"0123456789abcdef\",\n      \"role\": \"user\",\n      \"content\": \"hi\",\n      \"parts\": []\n    }}\n  ]\n}}"
    )
}

#[test]
fn a_chat_from_a_newer_version_opens_read_only_and_is_never_rewritten() {
    let data = TempDir::new();
    let (_fake, svc) = service(&data);
    let file = data.0.join("chats").join(format!("{ID}.json"));
    let text = newer_chat();
    fs::write(&file, &text).unwrap();

    let got = svc.get(ID).unwrap();
    assert_eq!(got["chat"]["title"], "From a newer Observatory");
    assert!(
        got["readOnly"].as_str().unwrap().contains("newer version"),
        "{got}"
    );
    let row = serde_json::to_value(&svc.list(None).unwrap()[0]).unwrap();
    assert_eq!(row["read_only"], true);

    // Every way of changing it is refused with the reason, and the bytes stay as they were.
    let refusals = [
        svc.rename(ID, "x").map(|_| Value::Null),
        svc.pin(ID, true).map(|_| Value::Null),
        svc.send(Some(ID), "more", "qwen3:8b", Box::new(|_| {})),
    ];
    for r in refusals {
        let e = r.expect_err("a newer chat must not be changed");
        assert!(e.contains("read-only"), "{e}");
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
}

/// Adds a small text upload and returns its id.
fn text_upload(svc: &ChatService) -> String {
    let data = observatory_chats::base64::encode(b"hello");
    let added = crate::uploads::service::add(svc.uploads(), "notes.txt", &data, None).unwrap();
    added["attachment"]["id"].as_str().unwrap().to_owned()
}

fn upload_chat_id(svc: &ChatService, id: &str) -> Option<String> {
    let upload = svc.uploads().get(id).unwrap().unwrap();
    upload.chat_id().map(str::to_owned)
}

/// S1a review: a file attached to a message that could not be saved is not left marked as
/// sent, so trying again never meets "That file was already sent".
#[test]
fn attachments_of_a_refused_message_can_be_sent_again() {
    let data = TempDir::new();
    let (_fake, svc) = service(&data);
    fs::write(
        data.0.join("chats").join(format!("{ID}.json")),
        newer_chat(),
    )
    .unwrap();

    // A read-only chat is refused before the file is given to it.
    let upload = text_upload(&svc);
    let e = svc
        .send_with_files(
            Some(ID),
            "read this",
            "qwen3:8b",
            std::slice::from_ref(&upload),
            Box::new(|_| {}),
        )
        .expect_err("a read-only chat takes no message");
    assert!(e.contains("read-only"), "{e}");
    assert_eq!(upload_chat_id(&svc, &upload), None);

    // A chat that can't be saved (disk full) gives the file back too.
    let chat = svc.create("qwen3:8b").unwrap();
    let chat_id = chat["id"].as_str().unwrap().to_owned();
    for kind in [
        std::io::ErrorKind::StorageFull,
        std::io::ErrorKind::PermissionDenied,
    ] {
        let _fault = observatory_chats::fault::inject(
            &data.0.join("chats"),
            observatory_chats::fault::Fault::WriteFails(kind),
        );
        let e = svc
            .send_with_files(
                Some(&chat_id),
                "read this",
                "qwen3:8b",
                std::slice::from_ref(&upload),
                Box::new(|_| {}),
            )
            .expect_err("the save fails");
        assert!(!e.contains("already sent"), "{e}");
        assert_eq!(upload_chat_id(&svc, &upload), None, "{kind:?}");
    }
    // Nothing was saved in the chat, and the upload is still free to send.
    assert_eq!(svc.get(&chat_id).unwrap()["chat"]["messages"], json!([]));
    assert!(
        crate::uploads::service::resolve_new(svc.uploads(), &[upload]).is_ok(),
        "the file can be attached again"
    );
}

#[test]
fn damaged_chat_files_are_listed_and_moved_aside_never_deleted() {
    let data = TempDir::new();
    let (_fake, svc) = service(&data);
    let chats = data.0.join("chats");
    fs::write(chats.join(format!("{ID}.json")), "{ truncated").unwrap();
    let good = svc.create("qwen3:8b").unwrap();

    let reply = svc.damaged().unwrap();
    assert_eq!(reply["files"].as_array().unwrap().len(), 1);
    let entry = &reply["files"][0];
    assert_eq!(entry["file"], format!("{ID}.json"));
    assert!(entry["reason"].as_str().unwrap().contains("not valid JSON"));
    assert_eq!(entry["bytes"], 11);
    // "Show folder" opens the chats folder, which open_folder's rules accept.
    let folder = reply["folder"].as_str().unwrap();
    assert!(crate::data::folders::allowed_folder(folder, std::slice::from_ref(&data.0)).is_ok());

    // A readable chat is never moved; names that are not chat files are refused.
    let good_file = format!("{}.json", good["id"].as_str().unwrap());
    assert!(svc.move_aside(&good_file).is_err());
    assert!(svc.move_aside("..\\settings.json").is_err());
    assert!(svc.move_aside("settings.json").is_err());

    let moved = svc.move_aside(&format!("{ID}.json")).unwrap();
    let path = std::path::PathBuf::from(moved["path"].as_str().unwrap());
    assert_eq!(fs::read_to_string(&path).unwrap(), "{ truncated");
    assert!(path.starts_with(chats.join("damaged")));
    assert!(
        svc.damaged().unwrap()["files"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        svc.list(None).unwrap().len(),
        1,
        "the good chat is untouched"
    );
}

fn age(path: &std::path::Path) {
    let old = SystemTime::now() - Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(old)
        .unwrap();
}

#[test]
fn start_up_removes_left_over_temporary_files_and_moves_orphaned_uploads() {
    let data = TempDir::new();
    let (_fake, svc) = service(&data);
    let chats = data.0.join("chats");
    let uploads = data.0.join("uploads");
    fs::create_dir_all(&uploads).unwrap();
    fs::create_dir_all(data.0.join("exports")).unwrap();
    let stale = [
        chats.join(format!("{ID}.json.deadbeef.tmp")),
        data.0.join("settings.json.0badf00d.tmp"),
        uploads.join("0123456789abcdef01234567.json.12345678.tmp"),
        data.0.join("exports").join("chat.md.abcdef01.tmp"),
    ];
    for p in &stale {
        fs::write(p, "half").unwrap();
        age(p);
    }
    // A temporary file from a save running right now is left alone.
    let fresh = chats.join("bbbbbbbbbbbbbbbbbbbbbbbb.json.cafebabe.tmp");
    fs::write(&fresh, "in progress").unwrap();
    // An upload data file whose description never got written.
    let orphan = uploads.join("1123456789abcdef01234567.pdf");
    fs::write(&orphan, "%PDF").unwrap();
    age(&orphan);
    // Files that are not Observatory's temporary files are never touched.
    let keep = data.0.join("notes.tmp");
    fs::write(&keep, "x").unwrap();
    age(&keep);
    // Skills: CORE.md at the top, SKILL.md two folders down; deeper folders are not the
    // skills store's, so they are left alone.
    let skill = data.0.join("skills").join("general").join("notes");
    fs::create_dir_all(skill.join("deeper")).unwrap();
    let skill_temps = [
        data.0.join("skills").join("CORE.md.11111111.tmp"),
        skill.join("SKILL.md.22222222.tmp"),
    ];
    for p in &skill_temps {
        fs::write(p, "half").unwrap();
        age(p);
    }
    let fresh_skill = skill.join("SKILL.md.33333333.tmp");
    fs::write(&fresh_skill, "in progress").unwrap();
    let deeper = skill.join("deeper").join("SKILL.md.44444444.tmp");
    fs::write(&deeper, "not ours").unwrap();
    age(&deeper);

    let notes = startup_cleanup(&crate::paths::AppPaths::under(&data.0), &svc);
    for p in stale.iter().chain(&skill_temps) {
        assert!(!p.exists(), "{}", p.display());
    }
    assert!(fresh.exists());
    assert!(fresh_skill.exists());
    assert!(deeper.exists());
    assert!(keep.exists());
    assert!(
        notes
            .iter()
            .any(|n| n.contains("2 temporary file(s)") && n.ends_with("in skills")),
        "{notes:?}"
    );
    assert!(!orphan.exists());
    assert_eq!(
        fs::read(uploads.join("orphans").join("1123456789abcdef01234567.pdf")).unwrap(),
        b"%PDF"
    );
    assert_eq!(notes.len(), 6, "{notes:?}");
    assert!(
        notes
            .iter()
            .all(|n| !n.contains(&*data.0.to_string_lossy())),
        "no full paths in the log"
    );
    // A second start finds nothing more to do.
    assert!(startup_cleanup(&crate::paths::AppPaths::under(&data.0), &svc).is_empty());
}
