//! S3 primitives: chats and their uploads moved out (trash) and back without overwriting,
//! create-only inserts, and single uploads imported from a LOCAL-shaped folder.

use crate::tests::TempDir;
use crate::{ChatStore, NewUpload, SentMark, UploadStore, now_iso};
use std::fs;

fn upload(store: &UploadStore, text: &str) -> String {
    store
        .save(NewUpload {
            name: "a.txt".into(),
            format: Some(crate::Format::Text),
            bytes: text.as_bytes().to_vec(),
            text: text.into(),
            ..NewUpload::default()
        })
        .unwrap()
        .id()
        .to_owned()
}

#[test]
fn a_chat_and_its_uploads_move_out_and_back_byte_for_byte() {
    let tmp = TempDir::new("s3-move");
    let chats = ChatStore::open(&tmp.0).unwrap();
    let uploads = UploadStore::new(&tmp.0);
    let chat = chats.create("m").unwrap();
    let other = chats.create("m").unwrap();
    let mine = upload(&uploads, "mine");
    let theirs = upload(&uploads, "theirs");
    let unsent = upload(&uploads, "unsent");
    assert!(matches!(
        uploads.mark_sent(&mine, chat.id()),
        Ok(SentMark::Marked(_))
    ));
    assert!(matches!(
        uploads.mark_sent(&theirs, other.id()),
        Ok(SentMark::Marked(_))
    ));
    let chat_bytes = chats.raw_bytes(chat.id()).unwrap().unwrap();
    let meta_before = fs::read(uploads.dir().join(format!("{mine}.json"))).unwrap();

    let trash = tmp.0.join("trash-entry");
    fs::create_dir_all(&trash).unwrap();
    let moved = uploads
        .take_for_chat(chat.id(), &trash.join("uploads"))
        .unwrap();
    assert_eq!(moved, vec![mine.clone()]);
    assert!(chats.move_out(chat.id(), &trash.join("chat.json")).unwrap());
    assert!(chats.get(chat.id()).unwrap().is_none());
    assert!(uploads.has(&theirs) && uploads.has(&unsent) && !uploads.has(&mine));
    assert!(
        !chats.move_out(chat.id(), &trash.join("x.json")).unwrap(),
        "gone already"
    );

    // Back again: identical bytes.
    assert_eq!(
        uploads.put_back(&trash.join("uploads")).unwrap(),
        vec![mine.clone()]
    );
    chats.move_in(chat.id(), &trash.join("chat.json")).unwrap();
    assert_eq!(chats.raw_bytes(chat.id()).unwrap().unwrap(), chat_bytes);
    assert_eq!(
        fs::read(uploads.dir().join(format!("{mine}.json"))).unwrap(),
        meta_before
    );
    assert_eq!(
        fs::read(uploads.dir().join(format!("{mine}.txt"))).unwrap(),
        b"mine"
    );
}

#[test]
fn nothing_is_ever_overwritten_on_the_way_back() {
    let tmp = TempDir::new("s3-nooverwrite");
    let chats = ChatStore::open(&tmp.0).unwrap();
    let uploads = UploadStore::new(&tmp.0);
    let chat = chats.create("m").unwrap();
    let id = chat.id().to_owned();
    let aside = tmp.0.join("aside.json");
    assert!(chats.move_out(&id, &aside).unwrap());
    // Another chat with the same id appeared (a restore or an import).
    assert!(chats.insert_new(&id, b"{\"id\":\"x\"}").unwrap());
    assert!(
        !chats.insert_new(&id, b"other").unwrap(),
        "insert_new is create-only"
    );
    let err = chats.move_in(&id, &aside).unwrap_err().to_string();
    assert!(err.contains("already here"), "{err}");
    assert!(aside.exists(), "the trashed copy is kept");

    // Uploads: a different file with the same name refuses the whole move.
    let up = upload(&uploads, "one");
    let dir = tmp.0.join("u");
    assert!(matches!(
        uploads.mark_sent(&up, &id),
        Ok(SentMark::Marked(_))
    ));
    uploads.take_for_chat(&id, &dir).unwrap();
    fs::write(uploads.dir().join(format!("{up}.txt")), b"different").unwrap();
    assert!(uploads.put_back(&dir).is_err());
    assert!(dir.join(format!("{up}.json")).exists() && dir.join(format!("{up}.txt")).exists());
    // The same bytes already back count as back (a restore cut short is finished).
    fs::write(uploads.dir().join(format!("{up}.txt")), b"one").unwrap();
    assert_eq!(uploads.put_back(&dir).unwrap(), vec![up.clone()]);
    assert!(!dir.join(format!("{up}.txt")).exists());
}

#[test]
fn one_upload_imports_as_is_or_as_a_separate_copy_and_the_source_is_untouched() {
    let tmp = TempDir::new("s3-cand");
    let source = tmp.0.join("local-uploads");
    fs::create_dir_all(&source).unwrap();
    let id = "0123456789abcdef01234567";
    let chat = "aaaaaaaaaaaaaaaaaaaaaaaa";
    let meta = format!(
        "{{\n  \"version\": 1,\n  \"id\": \"{id}\",\n  \"name\": \"n.txt\",\n  \"kind\": \"text\",\n  \"format\": \"text\",\n  \"mime\": \"text/plain\",\n  \"size\": 5,\n  \"text\": \"hello\",\n  \"createdAt\": \"{}\",\n  \"chatId\": \"{chat}\"\n}}",
        now_iso()
    );
    fs::write(source.join(format!("{id}.json")), &meta).unwrap();
    fs::write(source.join(format!("{id}.txt")), b"hello").unwrap();
    let before = fs::read(source.join(format!("{id}.json"))).unwrap();

    let c = UploadStore::check_candidate(&source, id).unwrap();
    assert_eq!(c.chat_id.as_deref(), Some(chat));
    let store = UploadStore::new(tmp.0.join("data"));
    assert!(store.import_candidate(&source, &c, None).unwrap());
    assert!(
        !store.import_candidate(&source, &c, None).unwrap(),
        "never twice"
    );
    assert_eq!(
        fs::read(store.dir().join(format!("{id}.json"))).unwrap(),
        meta.as_bytes()
    );

    let copy = "bbbbbbbbbbbbbbbbbbbbbbbb";
    let copy_chat = "cccccccccccccccccccccccc";
    assert!(
        store
            .import_candidate(&source, &c, Some((copy, copy_chat)))
            .unwrap()
    );
    let got = store.get(copy).unwrap().unwrap();
    assert_eq!(got.chat_id(), Some(copy_chat));
    assert_eq!(store.read_bytes(&got).unwrap(), b"hello");
    assert_eq!(fs::read(source.join(format!("{id}.json"))).unwrap(), before);

    // Changed after the check: refused.
    fs::write(source.join(format!("{id}.txt")), b"hello, longer").unwrap();
    let other = UploadStore::new(tmp.0.join("data2"));
    assert!(other.import_candidate(&source, &c, None).is_err());
    assert!(UploadStore::check_candidate(&source, "../x").is_err());
}
