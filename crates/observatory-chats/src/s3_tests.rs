//! S3 primitives: chats and their uploads moved out (trash) and back without overwriting.

use crate::tests::TempDir;
use crate::{ChatStore, NewUpload, SentMark, UploadStore};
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
    // Another chat with the same id appeared (a restore).
    fs::write(chats.dir().join(format!("{id}.json")), b"{\"id\":\"x\"}").unwrap();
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
