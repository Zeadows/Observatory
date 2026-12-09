//! The chat index (S6a): never the source of truth, rebuilt when missing, damaged or stale.

use crate::tests::TempDir;
use crate::*;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbb";

fn chat_text(id: &str, title: &str, updated: &str) -> String {
    format!(
        "{{\n  \"version\": 1,\n  \"id\": \"{id}\",\n  \"title\": \"{title}\",\n  \"titleSetByUser\": false,\n  \"model\": \"m\",\n  \"createdAt\": \"2026-01-01T00:00:00.000Z\",\n  \"updatedAt\": \"{updated}\",\n  \"messages\": []\n}}"
    )
}

/// Writes a chat file as another program would, with its change time an hour ago (so the
/// index may trust it at once).
fn put(dir: &Path, id: &str, title: &str, updated: &str) {
    fs::create_dir_all(dir.join("chats")).unwrap();
    let path = dir.join("chats").join(format!("{id}.json"));
    fs::write(&path, chat_text(id, title, updated)).unwrap();
    age(&path);
}

fn age(path: &Path) {
    let f = fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
}

fn titles(store: &ChatStore) -> Vec<String> {
    store.list().unwrap().into_iter().map(|s| s.title).collect()
}

#[test]
fn a_list_builds_the_index_and_a_new_store_lists_from_it_without_reading_unchanged_files() {
    let tmp = TempDir::new("index-build");
    let store = ChatStore::open(tmp.path()).unwrap();
    put(tmp.path(), A, "Alpha", "2026-01-02T00:00:00.000Z");
    put(tmp.path(), B, "Beta", "2026-01-03T00:00:00.000Z");
    assert!(!store.index_path().exists());
    assert_eq!(titles(&store), ["Beta", "Alpha"]);
    assert_eq!(store.index_health(), IndexHealth::Missing);
    assert!(
        store.index_path().exists(),
        "the first list saves the index"
    );
    assert_eq!(store.index_path(), tmp.path().join(INDEX_FILE));

    // Change Alpha's text but keep its size and change time: an index that is used, not the
    // file, still says "Alpha". (Only to prove the file is not read again; a real change
    // moves the time.)
    let path = tmp.path().join("chats").join(format!("{A}.json"));
    let before = fs::metadata(&path).unwrap();
    fs::write(&path, chat_text(A, "Alpho", "2026-01-02T00:00:00.000Z")).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(before.modified().unwrap())
        .unwrap();
    let cold = ChatStore::open(tmp.path()).unwrap();
    assert_eq!(titles(&cold), ["Beta", "Alpha"]);
    assert_eq!(cold.index_health(), IndexHealth::Loaded);
}

#[test]
fn a_changed_new_or_removed_file_is_noticed() {
    let tmp = TempDir::new("index-stale");
    put(tmp.path(), A, "Alpha", "2026-01-02T00:00:00.000Z");
    let store = ChatStore::open(tmp.path()).unwrap();
    assert_eq!(titles(&store), ["Alpha"]);
    // Another program rewrites it (new size and time) and adds one.
    put(tmp.path(), A, "Alpha renamed", "2026-01-02T00:00:00.000Z");
    put(tmp.path(), B, "Beta", "2026-01-04T00:00:00.000Z");
    assert_eq!(titles(&store), ["Beta", "Alpha renamed"]);
    fs::remove_file(tmp.path().join("chats").join(format!("{B}.json"))).unwrap();
    assert_eq!(titles(&store), ["Alpha renamed"]);
    // A store opened later, over a stale saved index, agrees.
    store.flush_index();
    put(tmp.path(), A, "Alpha again", "2026-01-02T00:00:00.000Z");
    assert_eq!(
        titles(&ChatStore::open(tmp.path()).unwrap()),
        ["Alpha again"]
    );
}

#[test]
fn a_damaged_index_is_detected_and_rebuilt_never_trusted() {
    let tmp = TempDir::new("index-damaged");
    put(tmp.path(), A, "Alpha", "2026-01-02T00:00:00.000Z");
    let store = ChatStore::open(tmp.path()).unwrap();
    titles(&store);
    let index = store.index_path().to_path_buf();
    let good = fs::read_to_string(&index).unwrap();
    assert!(good.contains("\"checksum\":\"fnv1a64:"));

    // Not JSON at all.
    fs::write(&index, "{ not json").unwrap();
    let s = ChatStore::open(tmp.path()).unwrap();
    assert_eq!(titles(&s), ["Alpha"]);
    assert!(matches!(s.index_health(), IndexHealth::Damaged(_)));
    // Rebuilt and saved: the next store reads it as a good index.
    let again = ChatStore::open(tmp.path()).unwrap();
    assert_eq!(titles(&again), ["Alpha"]);
    assert_eq!(again.index_health(), IndexHealth::Loaded);

    // Valid JSON with one changed letter in a title: the checksum catches it.
    fs::write(&index, good.replace("Alpha", "Alphx")).unwrap();
    let s = ChatStore::open(tmp.path()).unwrap();
    assert_eq!(titles(&s), ["Alpha"]);
    assert_eq!(
        s.index_health(),
        IndexHealth::Damaged("its checksum does not match".into())
    );

    // A well-formed index naming a file that is not a chat id.
    let odd = good.replace(A, "../../evil");
    fs::write(&index, odd).unwrap();
    let s = ChatStore::open(tmp.path()).unwrap();
    assert_eq!(titles(&s), ["Alpha"]);
    assert!(matches!(s.index_health(), IndexHealth::Damaged(_)));

    // Another shape.
    fs::write(
        &index,
        r#"{"format":"observatory-chat-index","version":1,"entries":7}"#,
    )
    .unwrap();
    let s = ChatStore::open(tmp.path()).unwrap();
    assert_eq!(titles(&s), ["Alpha"]);
    assert!(matches!(s.index_health(), IndexHealth::Damaged(_)));
}

#[test]
fn a_newer_versions_index_is_not_trusted_and_never_overwritten() {
    let tmp = TempDir::new("index-newer");
    put(tmp.path(), A, "Alpha", "2026-01-02T00:00:00.000Z");
    let index = tmp.path().join(INDEX_FILE);
    let newer = r#"{"format":"observatory-chat-index","version":9,"rows":{"x":1}}"#;
    fs::write(&index, newer).unwrap();
    let store = ChatStore::open(tmp.path()).unwrap();
    assert_eq!(titles(&store), ["Alpha"]);
    assert_eq!(store.index_health(), IndexHealth::Newer(9));
    store.flush_index();
    assert_eq!(fs::read_to_string(&index).unwrap(), newer);
}

#[test]
fn damaged_and_read_only_chats_behave_as_before() {
    let tmp = TempDir::new("index-damaged-chats");
    put(tmp.path(), A, "Alpha", "2026-01-02T00:00:00.000Z");
    fs::write(
        tmp.path().join("chats").join(format!("{B}.json")),
        "{ broken",
    )
    .unwrap();
    let newer = "cccccccccccccccccccccccc";
    let text = chat_text(newer, "From the future", "2026-01-05T00:00:00.000Z")
        .replace("\"version\": 1", "\"version\": 7");
    fs::write(tmp.path().join("chats").join(format!("{newer}.json")), text).unwrap();
    let store = ChatStore::open(tmp.path()).unwrap();
    let list = store.list().unwrap();
    assert_eq!(list.len(), 2, "the broken file is left out");
    assert!(list[0].read_only && list[0].title == "From the future");
    assert!(!list[1].read_only);
    assert_eq!(store.damaged().unwrap().len(), 1);
    // From the saved index too.
    store.flush_index();
    let cold = ChatStore::open(tmp.path()).unwrap();
    let list = cold.list().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list[0].read_only);
}

#[test]
fn saves_through_the_store_update_the_index_at_once() {
    let tmp = TempDir::new("index-saves");
    let store = ChatStore::open(tmp.path()).unwrap();
    let chat = store.create("m").unwrap();
    assert_eq!(titles(&store), ["New chat"]);
    store.rename(chat.id(), "Renamed").unwrap();
    store.set_pinned(chat.id(), true).unwrap();
    store
        .append_message(chat.id(), Message::user("hello", Vec::new()))
        .unwrap();
    let list = store.list().unwrap();
    assert_eq!(list[0].title, "Renamed");
    assert!(list[0].pinned);
    assert_eq!(list[0].message_count, 1);
    // Its own saves are exact: the list read no chat file at all.
    assert_eq!(
        store.list_reads.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    // update_keep_time changes the file but not `updatedAt`.
    let updated = list[0].updated_at.clone();
    store
        .update_keep_time(chat.id(), |c| {
            c.set("note", "x");
            true
        })
        .unwrap();
    assert_eq!(store.list().unwrap()[0].updated_at, updated);
    // The trash: moved out, gone; moved back, here again.
    let aside = tmp.path().join("aside.json");
    assert!(store.move_out(chat.id(), &aside).unwrap());
    assert!(store.list().unwrap().is_empty());
    store.move_in(chat.id(), &aside).unwrap();
    assert_eq!(titles(&store), ["Renamed"]);
    assert!(store.delete(chat.id()).unwrap());
    assert!(store.list().unwrap().is_empty());
}

#[test]
fn a_file_changed_just_before_it_was_indexed_is_checked_again() {
    let tmp = TempDir::new("index-racy");
    let path = tmp.path().join("chats").join(format!("{A}.json"));
    let store = ChatStore::open(tmp.path()).unwrap();
    // Written "now" by another program (not aged): its entry is not trusted yet.
    fs::write(&path, chat_text(A, "Alpha", "2026-01-02T00:00:00.000Z")).unwrap();
    let when = fs::metadata(&path).unwrap().modified().unwrap();
    assert_eq!(titles(&store), ["Alpha"]);
    // Same size and the same time (a coarse file system could show exactly this).
    fs::write(&path, chat_text(A, "Alphb", "2026-01-02T00:00:00.000Z")).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(when)
        .unwrap();
    assert_eq!(titles(&store), ["Alphb"]);
}

#[test]
fn the_index_temp_file_is_swept_like_any_other() {
    let tmp = TempDir::new("index-sweep");
    let leftover = tmp.path().join(format!("{INDEX_FILE}.0badcafe.tmp"));
    fs::write(&leftover, "partial").unwrap();
    assert!(is_temp_name(&format!("{INDEX_FILE}.0badcafe.tmp")));
    let removed = sweep_temp_files(tmp.path(), Duration::ZERO);
    assert_eq!(removed, [format!("{INDEX_FILE}.0badcafe.tmp")]);
}

#[test]
fn the_list_matches_the_files_while_saves_run_alongside() {
    let tmp = TempDir::new("index-concurrent");
    let store = std::sync::Arc::new(ChatStore::open(tmp.path()).unwrap());
    let ids: Vec<String> = (0..8)
        .map(|_| store.create("m").unwrap().id().to_owned())
        .collect();
    let writers: Vec<_> = ids
        .iter()
        .cloned()
        .map(|id| {
            let s = std::sync::Arc::clone(&store);
            std::thread::spawn(move || {
                for n in 0..20 {
                    s.rename(&id, &format!("{id} {n}")).unwrap();
                }
            })
        })
        .collect();
    for _ in 0..20 {
        assert_eq!(store.list().unwrap().len(), 8);
    }
    for w in writers {
        w.join().unwrap();
    }
    let mut got = titles(&store);
    got.sort();
    let mut want: Vec<String> = ids.iter().map(|id| format!("{id} 19")).collect();
    want.sort();
    assert_eq!(got, want);
    // A store opened afresh agrees with the files.
    store.flush_index();
    let mut cold = titles(&ChatStore::open(tmp.path()).unwrap());
    cold.sort();
    assert_eq!(cold, want);
}

#[test]
fn an_overtaken_search_stops_and_a_current_one_matches_the_plain_search() {
    let tmp = TempDir::new("index-search");
    put(tmp.path(), A, "Alpha", "2026-01-02T00:00:00.000Z");
    put(tmp.path(), B, "Beta", "2026-01-03T00:00:00.000Z");
    let store = ChatStore::open(tmp.path()).unwrap();
    assert_eq!(
        store.search_cancellable("alp").unwrap(),
        Some(store.search("alp").unwrap())
    );
    assert_eq!(
        store.search_cancellable("").unwrap(),
        Some(store.list().unwrap())
    );
    // A search whose generation is no longer current gives up at the first file.
    store.search_cancellable("x").unwrap();
    assert_eq!(store.search_overtaken_for_test("alp"), None);
}
