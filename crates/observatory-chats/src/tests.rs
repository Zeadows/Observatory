//! Behaviour tests. Each test works in its own folder under the system temp folder.

use crate::json::js_number;
use crate::store::snippet;
use crate::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;

/// A fresh folder under the temp folder, removed again when the test ends.
pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new(name: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "observatory-chats-{name}-{}-{}-{:016x}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed),
            crate::ids::random_u64()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What LOCAL's `ChatStore.create({ model: 'm' })` writes, by hand from `chats.js`:
/// `JSON.stringify(chat, null, 2)`, two-space indent, no trailing newline.
pub(crate) const NEW_CHAT_FIXTURE: &str = r#"{
  "version": 1,
  "id": "0123456789abcdef01234567",
  "title": "New chat",
  "titleSetByUser": false,
  "model": "m",
  "createdAt": "2026-12-09T10:00:00.000Z",
  "updatedAt": "2026-12-09T10:00:00.000Z",
  "messages": []
}"#;

/// A fuller chat: a user message with attachments and an assistant message with every field
/// `chat-stream.js` writes, plus fields this crate does not know at both levels, awkward
/// strings and JavaScript-style numbers. `<LS>` stands for U+2028, which JSON.stringify
/// leaves unescaped. (Checked once against Node's JSON.stringify output.)
const FULL_FIXTURE: &str = r#"{
  "version": 1,
  "id": "a1b2c3d4e5f60718293a4b5c",
  "title": "Lighthouses",
  "titleSetByUser": true,
  "model": "gemma:8k",
  "createdAt": "2026-12-01T09:00:00.000Z",
  "updatedAt": "2026-12-01T09:05:30.125Z",
  "messages": [
    {
      "id": "0123456789abcdef",
      "role": "user",
      "content": "Tell me about \"lighthouses\"\non rocky coasts \\ \u001f<LS> é😀",
      "createdAt": "2026-12-01T09:00:01.000Z",
      "attachments": [
        {
          "id": "f1",
          "name": "notes.txt",
          "size": 1200
        }
      ],
      "futureFlag": {
        "1": "one",
        "2": "two",
        "b": 1
      }
    },
    {
      "id": "fedcba9876543210",
      "role": "assistant",
      "content": "They guide ships.",
      "thinking": "Short answer.",
      "model": "gemma:8k",
      "think": true,
      "createdAt": "2026-12-01T09:00:02.500Z",
      "stopped": false,
      "error": null,
      "stats": {
        "total_duration": 1234567890,
        "eval_count": 42,
        "tokens_per_second": 12.5,
        "ratio": 0.1,
        "big": 1e+21,
        "tiny": 1e-7,
        "whole": 1500,
        "neg": -3.25,
        "contextLimit": 8192
      },
      "mode": "developer",
      "lookups": [
        {
          "id": "1111222233334444",
          "tool": "read_file",
          "args": {
            "path": "a.md"
          },
          "output": "x",
          "status": "done"
        }
      ],
      "skills": [
        {
          "name": "tone",
          "status": "loaded"
        }
      ],
      "skillCost": {
        "list": 120,
        "loaded": 800
      }
    }
  ],
  "folder": "Work",
  "tags": [],
  "meta": {}
}"#;

pub(crate) fn full_fixture() -> String {
    FULL_FIXTURE.replace("<LS>", "\u{2028}")
}

fn chat_file(store: &ChatStore, id: &str) -> PathBuf {
    store.dir().join(format!("{id}.json"))
}

/// Puts a chat file into a folder as LOCAL would have.
pub(crate) fn put(dir: &Path, id: &str, text: &str) {
    fs::write(dir.join(format!("{id}.json")), text).unwrap();
}

/// A minimal valid chat file with a chosen id and update time.
pub(crate) fn chat_text(id: &str, updated_at: &str, title: &str) -> String {
    format!(
        "{{\n  \"version\": 1,\n  \"id\": \"{id}\",\n  \"title\": \"{title}\",\n  \"titleSetByUser\": false,\n  \"model\": \"m\",\n  \"createdAt\": \"2026-01-01T00:00:00.000Z\",\n  \"updatedAt\": \"{updated_at}\",\n  \"messages\": []\n}}"
    )
}

#[test]
fn new_chat_is_byte_exact_with_local() {
    let chat = Chat::new("0123456789abcdef01234567", "m", "2026-12-09T10:00:00.000Z");
    assert_eq!(chat.to_json_string(), NEW_CHAT_FIXTURE);
}

#[test]
fn local_messages_are_built_byte_exact() {
    let mut chat = Chat::parse(&full_fixture()).unwrap();
    // Rebuild both messages from scratch with the constructors; the file must not change.
    let old = chat.messages().to_vec();
    let mut user = Message::user_at(
        "0123456789abcdef",
        old[0].content(),
        "2026-12-01T09:00:01.000Z",
        old[0].attachments().to_vec(),
    );
    user.set("futureFlag", old[0].get("futureFlag").unwrap().clone());
    let mut stats = old[1].stats().unwrap().clone();
    stats.remove("contextLimit");
    let assistant = Message::assistant(AssistantReply {
        id: "fedcba9876543210".into(),
        content: "They guide ships.".into(),
        thinking: "Short answer.".into(),
        model: "gemma:8k".into(),
        think: true.into(),
        created_at: "2026-12-01T09:00:02.500Z".into(),
        stopped: false,
        error: None,
        stats: Some(stats),
        context_limit: Some(8192),
        extra_stats: JsonObject::new(),
        developer: true,
        lookups: old[1].lookups().to_vec(),
        skills: old[1].skills().to_vec(),
        skill_cost: old[1].skill_cost().cloned(),
    });
    *chat.messages_mut() = vec![user, assistant];
    assert_eq!(chat.to_json_string(), full_fixture());
}

#[test]
fn local_file_round_trips_byte_for_byte() {
    let text = full_fixture();
    let chat = Chat::parse(&text).unwrap();
    assert_eq!(chat.to_json_string(), text);
    assert_eq!(chat.id(), "a1b2c3d4e5f60718293a4b5c");
    assert_eq!(chat.version(), Some(1));
    assert!(chat.title_set_by_user());
    let reply = &chat.messages()[1];
    assert_eq!(reply.role(), "assistant");
    assert_eq!(reply.thinking(), "Short answer.");
    assert_eq!(reply.context_limit(), Some(8192));
    assert_eq!(reply.error(), None);
    assert!(!reply.stopped());
    assert_eq!(reply.lookups().len(), 1);
    assert_eq!(chat.messages()[0].attachments().len(), 1);
}

#[test]
fn store_round_trip_survives_reopen() {
    let tmp = TempDir::new("roundtrip");
    let store = ChatStore::open(tmp.path()).unwrap();
    let chat = store.create("m").unwrap();
    assert!(is_valid_chat_id(chat.id()));
    assert_eq!(chat.title(), "New chat");
    assert_eq!(chat.created_at(), chat.updated_at());
    let msg = Message::user("remember me", Vec::new());
    assert!(is_valid_message_id(msg.id()));
    assert!(msg.get("attachments").is_none());
    store
        .append_message(chat.id(), msg.clone())
        .unwrap()
        .unwrap();

    let again = ChatStore::open(tmp.path()).unwrap(); // like restarting the app
    let loaded = again.get(chat.id()).unwrap().unwrap();
    assert_eq!(loaded.messages(), &[msg]);
    assert_eq!(loaded.model(), "m");
    let on_disk = fs::read_to_string(chat_file(&again, chat.id())).unwrap();
    assert_eq!(on_disk, loaded.to_json_string());
    assert!(again.list().unwrap().iter().any(|c| c.id == chat.id()));
    assert!(again.get("ffffffffffffffffffffffff").unwrap().is_none());
}

#[test]
fn unknown_fields_survive_a_change() {
    let tmp = TempDir::new("unknown");
    let store = ChatStore::open(tmp.path()).unwrap();
    let text = full_fixture();
    put(store.dir(), "a1b2c3d4e5f60718293a4b5c", &text);

    store
        .update_last_message("a1b2c3d4e5f60718293a4b5c", |m| m.set_content("Edited."))
        .unwrap()
        .unwrap();
    let saved = fs::read_to_string(chat_file(&store, "a1b2c3d4e5f60718293a4b5c")).unwrap();
    let chat = Chat::parse(&saved).unwrap();
    // Only the edited text and updatedAt changed; everything else is where it was.
    let expected = text
        .replace("\"They guide ships.\"", "\"Edited.\"")
        .replace("2026-12-01T09:05:30.125Z", chat.updated_at());
    assert_eq!(saved, expected);
    assert_eq!(chat.get("folder").and_then(JsonValue::as_str), Some("Work"));
    assert!(chat.messages()[0].get("futureFlag").is_some());

    // A new unknown field goes at the end, as a JavaScript object would put it.
    store
        .update("a1b2c3d4e5f60718293a4b5c", |c| {
            c.set("pinned", true);
            c.messages_mut()[0].set("seen", 3u64);
            true
        })
        .unwrap();
    let saved = fs::read_to_string(chat_file(&store, "a1b2c3d4e5f60718293a4b5c")).unwrap();
    assert!(saved.ends_with("  \"meta\": {},\n  \"pinned\": true\n}"));
    assert!(saved.contains("        \"b\": 1\n      },\n      \"seen\": 3\n    },"));
}

#[test]
fn update_message_by_id_and_missing_message() {
    let tmp = TempDir::new("updmsg");
    let store = ChatStore::open(tmp.path()).unwrap();
    let chat = store.create("m").unwrap();
    let id = chat.id().to_owned();
    assert!(matches!(
        store.update_last_message(&id, |_| {}),
        Err(ChatError::MessageNotFound { .. })
    ));
    let a = Message::user("first", Vec::new());
    let b = Message::user("second", Vec::new());
    store.append_message(&id, a.clone()).unwrap();
    store.append_message(&id, b).unwrap();
    let chat = store
        .update_message(&id, a.id(), |m| m.set_content("changed"))
        .unwrap()
        .unwrap();
    assert_eq!(chat.messages()[0].content(), "changed");
    assert_eq!(chat.messages()[1].content(), "second");
    let err = store
        .update_message(&id, "0000000000000000", |_| {})
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        format!("Chat {id} has no message 0000000000000000")
    );
    assert!(
        store
            .update_message("ffffffffffffffffffffffff", "x", |_| {})
            .unwrap()
            .is_none()
    );
}

#[test]
fn invalid_ids_never_reach_the_disk() {
    let tmp = TempDir::new("ids");
    let store = ChatStore::open(tmp.path()).unwrap();
    for id in [
        "../x",
        "../settings",
        "..\\x",
        "C:/Windows",
        "",
        "0123456789ABCDEF01234567",
        "0123456789abcdef0123456",
        "0123456789abcdef012345678",
        "0123456789abcdef0123456g",
    ] {
        assert!(
            matches!(store.get(id), Err(ChatError::InvalidId(_))),
            "{id}"
        );
        assert!(matches!(store.delete(id), Err(ChatError::InvalidId(_))));
        assert!(matches!(
            store.rename(id, "x"),
            Err(ChatError::InvalidId(_))
        ));
        assert!(matches!(
            store.append_message(id, Message::user("x", Vec::new())),
            Err(ChatError::InvalidId(_))
        ));
    }
    assert_eq!(
        store.get("../x").unwrap_err().to_string(),
        "\"../x\" is not a valid chat id"
    );
    assert!(fs::read_dir(store.dir()).unwrap().next().is_none());
}

#[test]
fn pinning_adds_one_key_keeps_the_time_and_unpinning_restores_the_bytes() {
    let tmp = TempDir::new("pin");
    let store = ChatStore::open(tmp.path()).unwrap();
    let id = "0123456789abcdef01234567";
    put(store.dir(), id, NEW_CHAT_FIXTURE);
    assert!(!store.list().unwrap()[0].pinned);
    let chat = store.set_pinned(id, true).unwrap().unwrap();
    assert!(chat.pinned());
    let text = fs::read_to_string(chat_file(&store, id)).unwrap();
    // Only the key is added (at the end); the time is not touched.
    assert_eq!(
        text,
        NEW_CHAT_FIXTURE.replace(
            "\"messages\": []\n}",
            "\"messages\": [],\n  \"pinned\": true\n}"
        )
    );
    let summary = &store.list().unwrap()[0];
    assert!(summary.pinned);
    assert_eq!(summary.updated_at, "2026-12-09T10:00:00.000Z");
    // Pinning twice changes nothing; unpinning gives LOCAL's bytes back.
    store.set_pinned(id, true).unwrap();
    store.set_pinned(id, false).unwrap();
    assert_eq!(
        fs::read_to_string(chat_file(&store, id)).unwrap(),
        NEW_CHAT_FIXTURE
    );
    assert_eq!(
        store.raw_bytes(id).unwrap().unwrap(),
        NEW_CHAT_FIXTURE.as_bytes()
    );
    assert!(
        store
            .set_pinned("ffffffffffffffffffffffff", true)
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .raw_bytes("ffffffffffffffffffffffff")
            .unwrap()
            .is_none()
    );
    assert!(store.set_pinned("../x", true).is_err());
}

#[test]
fn list_skips_damaged_files_and_strangers() {
    let tmp = TempDir::new("damaged");
    let store = ChatStore::open(tmp.path()).unwrap();
    let good = store.create("m").unwrap();
    put(store.dir(), "ffffffffffffffffffffffff", "{broken");
    put(store.dir(), "eeeeeeeeeeeeeeeeeeeeeeee", "[1, 2]");
    put(
        store.dir(),
        "dddddddddddddddddddddddd",
        r#"{"id": "dddddddddddddddddddddddd", "title": "x"}"#,
    );
    // Valid inside, but the id does not match the file name.
    put(
        store.dir(),
        "cccccccccccccccccccccccc",
        &chat_text("bbbbbbbbbbbbbbbbbbbbbbbb", "2026-01-01T00:00:00.000Z", "x"),
    );
    fs::write(store.dir().join("notes.txt"), "ignore me").unwrap();
    fs::write(store.dir().join("NOT-AN-ID.json"), "{}").unwrap();
    let ids: Vec<String> = store.list().unwrap().into_iter().map(|c| c.id).collect();
    assert_eq!(ids, vec![good.id().to_owned()]);
    let err = store.get("ffffffffffffffffffffffff").unwrap_err();
    assert!(matches!(err, ChatError::Damaged { .. }));
    assert!(err.to_string().contains("is damaged and could not be read"));
}

#[test]
fn list_is_newest_first() {
    let tmp = TempDir::new("order");
    let store = ChatStore::open(tmp.path()).unwrap();
    put(
        store.dir(),
        "111111111111111111111111",
        &chat_text(
            "111111111111111111111111",
            "2026-03-01T00:00:00.000Z",
            "middle",
        ),
    );
    put(
        store.dir(),
        "222222222222222222222222",
        &chat_text(
            "222222222222222222222222",
            "2026-01-01T00:00:00.000Z",
            "oldest",
        ),
    );
    put(
        store.dir(),
        "333333333333333333333333",
        &chat_text(
            "333333333333333333333333",
            "2026-05-01T00:00:00.000Z",
            "newest",
        ),
    );
    let titles: Vec<String> = store.list().unwrap().into_iter().map(|c| c.title).collect();
    assert_eq!(titles, ["newest", "middle", "oldest"]);

    // Touching a chat moves it to the top.
    store
        .rename("222222222222222222222222", "  Renamed  ")
        .unwrap()
        .unwrap();
    let list = store.list().unwrap();
    assert_eq!(list[0].title, "Renamed");
    assert_eq!(list[0].message_count, 0);
    let renamed = store.get("222222222222222222222222").unwrap().unwrap();
    assert!(renamed.title_set_by_user());
}

#[test]
fn search_matches_title_or_message_with_snippet() {
    let tmp = TempDir::new("search");
    let store = ChatStore::open(tmp.path()).unwrap();
    let a = store.create("m").unwrap();
    let long = format!(
        "{}Tell me about lighthouses on   rocky\ncoasts and the keepers who {}",
        "x".repeat(50),
        "y".repeat(50)
    );
    store
        .append_message(a.id(), Message::user(&long, Vec::new()))
        .unwrap();
    store.rename(a.id(), "Lighthouses").unwrap();
    let b = store.create("m").unwrap();
    store
        .append_message(b.id(), Message::user("nothing here", Vec::new()))
        .unwrap();

    let by_title = store.search("LIGHTHOUSE").unwrap();
    assert_eq!(by_title.len(), 1);
    assert_eq!(by_title[0].id, a.id());

    let by_body = store.search("  ROCKY ").unwrap();
    assert_eq!(by_body.len(), 1);
    // 40 characters either side of "rocky", white space collapsed, cut marks at both ends.
    assert_eq!(
        by_body[0].snippet.as_deref(),
        Some(
            "...xxxxxxxxxTell me about lighthouses on rocky coasts and the keepers who yyyyyyyyyyyy..."
        )
    );
    assert!(store.search("no-such-words-anywhere").unwrap().is_empty());
    let everything = store.search("   ").unwrap();
    assert_eq!(everything.len(), 2);
    assert!(everything.iter().all(|c| c.snippet.is_none()));
}

#[test]
fn snippet_counts_like_javascript() {
    assert_eq!(snippet("short text", "text").as_deref(), Some("short text"));
    // Emoji count as two UTF-16 units, as in JavaScript.
    let s = format!("{}needle", "😀".repeat(30));
    assert_eq!(
        snippet(&s, "needle").unwrap(),
        format!("...{}needle", "😀".repeat(20))
    );
    assert_eq!(snippet("abc", "zzz"), None);
}

#[test]
fn concurrent_appends_all_land() {
    let tmp = TempDir::new("concurrent");
    let store = Arc::new(ChatStore::open(tmp.path()).unwrap());
    let id = store.create("m").unwrap().id().to_owned();
    let workers: Vec<_> = (0..8)
        .map(|t| {
            let store = Arc::clone(&store);
            let id = id.clone();
            thread::spawn(move || {
                for i in 0..10 {
                    let msg = Message::user(&format!("t{t} n{i}"), Vec::new());
                    store.append_message(&id, msg).unwrap().unwrap();
                }
            })
        })
        .collect();
    for w in workers {
        w.join().unwrap();
    }
    let chat = store.get(&id).unwrap().unwrap();
    assert_eq!(chat.messages().len(), 80);
    for t in 0..8 {
        for i in 0..10 {
            let text = format!("t{t} n{i}");
            assert!(
                chat.messages().iter().any(|m| m.content() == text),
                "{text} lost"
            );
        }
    }
    let names: Vec<String> = fs::read_dir(store.dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, [format!("{id}.json")], "no temporary files left");
}

#[test]
fn delete_and_delete_all() {
    let tmp = TempDir::new("delete");
    let store = ChatStore::open(tmp.path()).unwrap();
    let a = store.create("m").unwrap();
    store.create("m").unwrap();
    assert!(store.delete(a.id()).unwrap());
    assert!(store.get(a.id()).unwrap().is_none());
    assert!(!store.delete(a.id()).unwrap());
    assert!(store.rename(a.id(), "x").unwrap().is_none());
    assert_eq!(store.delete_all().unwrap(), 1);
    assert!(store.list().unwrap().is_empty());
}

#[test]
fn update_can_skip_saving() {
    let tmp = TempDir::new("skip");
    let store = ChatStore::open(tmp.path()).unwrap();
    let chat = store.create("m").unwrap();
    let before = fs::read(chat_file(&store, chat.id())).unwrap();
    let returned = store
        .update(chat.id(), |c| {
            c.set_title("not saved");
            false
        })
        .unwrap()
        .unwrap();
    assert_eq!(returned.title(), "not saved");
    assert_eq!(fs::read(chat_file(&store, chat.id())).unwrap(), before);
}

/// Every file in a folder with its bytes, to prove a folder was not changed.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.file_name().into_string().unwrap(),
                fs::read(e.path()).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

#[test]
fn import_copies_skips_existing_and_damaged_and_leaves_source_alone() {
    let tmp = TempDir::new("import");
    let source = tmp.path().join("local-chats");
    fs::create_dir_all(&source).unwrap();
    let full = full_fixture();
    put(&source, "a1b2c3d4e5f60718293a4b5c", &full);
    let other = chat_text(
        "222222222222222222222222",
        "2026-02-01T00:00:00.000Z",
        "Other",
    );
    put(&source, "222222222222222222222222", &other);
    put(
        &source,
        "333333333333333333333333",
        &chat_text(
            "333333333333333333333333",
            "2026-02-01T00:00:00.000Z",
            "From LOCAL",
        ),
    );
    put(&source, "ffffffffffffffffffffffff", "{broken");
    put(
        &source,
        "eeeeeeeeeeeeeeeeeeeeeeee",
        &chat_text("dddddddddddddddddddddddd", "2026-02-01T00:00:00.000Z", "x"),
    );
    fs::write(
        source.join("ffffffffffffffffffffffff.json.1a2b3c4d.tmp"),
        "half",
    )
    .unwrap();
    fs::write(source.join("readme.txt"), "hello").unwrap();
    let before = snapshot(&source);

    let store = ChatStore::open(tmp.path().join("observatory")).unwrap();
    // This chat is already in the store and must not be overwritten.
    let mine = chat_text(
        "333333333333333333333333",
        "2026-06-01T00:00:00.000Z",
        "Mine",
    );
    put(store.dir(), "333333333333333333333333", &mine);

    let report = store.import_from(&source).unwrap();
    assert_eq!(
        report.imported,
        ["222222222222222222222222", "a1b2c3d4e5f60718293a4b5c"]
    );
    assert_eq!(report.skipped_existing, ["333333333333333333333333"]);
    let damaged: Vec<&str> = report
        .skipped_damaged
        .iter()
        .map(|s| s.file.as_str())
        .collect();
    assert_eq!(
        damaged,
        [
            "eeeeeeeeeeeeeeeeeeeeeeee.json",
            "ffffffffffffffffffffffff.json"
        ]
    );
    assert!(report.skipped_damaged[0].reason.contains("does not match"));
    assert!(report.skipped_damaged[1].reason.contains("not valid JSON"));
    assert_eq!(
        report.ignored,
        ["ffffffffffffffffffffffff.json.1a2b3c4d.tmp", "readme.txt"]
    );

    // Copies are byte for byte; the existing chat is untouched; the source is unchanged.
    assert_eq!(
        fs::read_to_string(chat_file(&store, "a1b2c3d4e5f60718293a4b5c")).unwrap(),
        full
    );
    assert_eq!(
        fs::read_to_string(chat_file(&store, "222222222222222222222222")).unwrap(),
        other
    );
    assert_eq!(
        fs::read_to_string(chat_file(&store, "333333333333333333333333")).unwrap(),
        mine
    );
    assert_eq!(snapshot(&source), before);

    // Importing again copies nothing new.
    let again = store.import_from(&source).unwrap();
    assert!(again.imported.is_empty());
    assert_eq!(again.skipped_existing.len(), 3);
    assert_eq!(snapshot(&source), before);

    let missing = store.import_from(tmp.path().join("nowhere")).unwrap_err();
    assert!(
        missing
            .to_string()
            .starts_with("Could not read the folder to import from")
    );
}

#[test]
fn import_dry_run_reports_without_writing() {
    let tmp = TempDir::new("import-dry");
    let source = tmp.path().join("local-chats");
    fs::create_dir_all(&source).unwrap();
    let a = chat_text("222222222222222222222222", "2026-02-01T00:00:00.000Z", "A");
    put(&source, "222222222222222222222222", &a);
    put(&source, "ffffffffffffffffffffffff", "{broken");
    let before = snapshot(&source);
    let store = ChatStore::open(tmp.path().join("observatory")).unwrap();

    let dry = store.import_dry_run(&source).unwrap();
    assert_eq!(dry.imported, ["222222222222222222222222"]);
    assert_eq!(dry.skipped_damaged.len(), 1);
    assert!(store.list().unwrap().is_empty(), "a dry run writes nothing");
    assert_eq!(fs::read_dir(store.dir()).unwrap().count(), 0);

    // The real import then does exactly what the dry run said.
    let real = store.import_from(&source).unwrap();
    assert_eq!(real, dry);
    assert_eq!(snapshot(&source), before);
}

#[test]
fn default_title_matches_local() {
    assert_eq!(default_title("  hello\n\nworld  "), "hello world");
    assert_eq!(
        default_title(&"x".repeat(100)),
        format!("{}...", "x".repeat(57))
    );
    assert_eq!(default_title(&"x".repeat(60)), "x".repeat(60));
    assert_eq!(default_title("   "), "New chat");
}

#[test]
fn timestamps_match_to_iso_string() {
    use std::time::{Duration, UNIX_EPOCH};
    assert_eq!(iso_timestamp(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
    // 2024-02-29T23:59:59.007Z (a leap day).
    let t = UNIX_EPOCH + Duration::from_millis(1_709_251_199_007);
    assert_eq!(iso_timestamp(t), "2024-02-29T23:59:59.007Z");
    let now = now_iso();
    assert_eq!(now.len(), 24);
    assert!(now.ends_with('Z'));
}

#[test]
fn ids_have_local_shape_and_differ() {
    let ids: std::collections::HashSet<String> = (0..1000).map(|_| new_chat_id()).collect();
    assert_eq!(ids.len(), 1000);
    assert!(ids.iter().all(|id| is_valid_chat_id(id)));
    assert!(is_valid_message_id(&new_message_id()));
}

#[test]
fn numbers_print_like_javascript() {
    let cases = [
        (1500.0, "1500"),
        (0.1, "0.1"),
        (-3.25, "-3.25"),
        (-0.0, "0"),
        (1e21, "1e+21"),
        (1.5e21, "1.5e+21"),
        (1e20, "100000000000000000000"),
        (1e-7, "1e-7"),
        (1.25e-7, "1.25e-7"),
        (0.000001, "0.000001"),
        (123.456, "123.456"),
        (f64::NAN, "null"),
    ];
    for (x, want) in cases {
        assert_eq!(js_number(x), want, "{x}");
    }
}

#[test]
fn object_keys_keep_javascript_order() {
    let v = JsonValue::parse(r#"{"b": 1, "10": 2, "a": 3, "2": 4, "b": 5, "02": 6}"#).unwrap();
    assert_eq!(
        v.to_pretty_string(),
        "{\n  \"2\": 4,\n  \"10\": 2,\n  \"b\": 5,\n  \"a\": 3,\n  \"02\": 6\n}"
    );
}
