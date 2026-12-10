//! The trash (D10): a deleted chat and the files sent in it are kept for 30 days, restored byte
//! for byte, never over anything, and a delete cut short is undone at the next start.

use super::*;
use crate::test_support::TempDir;
use observatory_chats::{Format, NewUpload, SentMark};

struct Setup {
    _tmp: TempDir,
    data: PathBuf,
    chats: ChatStore,
    uploads: UploadStore,
    trash: Trash,
}

fn setup() -> Setup {
    let tmp = TempDir::new();
    let data = tmp.0.join("data");
    fs::create_dir_all(&data).unwrap();
    Setup {
        chats: ChatStore::open(&data).unwrap(),
        uploads: UploadStore::new(&data),
        trash: Trash::new(data.join("trash")),
        data,
        _tmp: tmp,
    }
}

fn upload(s: &Setup, text: &str, chat: Option<&str>) -> String {
    let id = s
        .uploads
        .save(NewUpload {
            name: "a.txt".into(),
            format: Some(Format::Text),
            bytes: text.as_bytes().to_vec(),
            text: text.into(),
            ..NewUpload::default()
        })
        .unwrap()
        .id()
        .to_owned();
    if let Some(chat) = chat {
        assert!(matches!(
            s.uploads.mark_sent(&id, chat),
            Ok(SentMark::Marked(_))
        ));
    }
    id
}

fn chat(s: &Setup, title: &str) -> String {
    let c = s.chats.create("qwen3:8b").unwrap();
    s.chats
        .update(c.id(), |c| {
            c.set_title(title);
            true
        })
        .unwrap();
    c.id().to_owned()
}

fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    crate::data::s3_fixture::snapshot(dir, &["trash"])
}

use std::collections::BTreeMap;

#[test]
fn a_deleted_chat_and_its_files_come_back_byte_for_byte() {
    let s = setup();
    let id = chat(&s, "Holiday plans");
    let other = chat(&s, "Other");
    let mine = upload(&s, "mine", Some(&id));
    let theirs = upload(&s, "theirs", Some(&other));
    let unsent = upload(&s, "draft", None);
    let before = files(&s.data);

    assert_eq!(s.trash.move_chat(&s.chats, &s.uploads, &id), Ok(true));
    assert!(s.chats.get(&id).unwrap().is_none());
    assert!(!s.uploads.has(&mine), "its file went with it");
    assert!(
        s.uploads.has(&theirs) && s.uploads.has(&unsent),
        "nothing else moved"
    );
    let items = s.trash.list();
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(
        (item.chat_id.as_str(), item.title.as_str()),
        (id.as_str(), "Holiday plans")
    );
    assert_eq!((item.days_left, item.uploads), (RETENTION_DAYS, 1));
    assert!(item.bytes > 0);
    let json = serde_json::to_value(item).unwrap();
    for key in [
        "id",
        "chatId",
        "title",
        "deletedAt",
        "daysLeft",
        "messages",
        "uploads",
        "bytes",
    ] {
        assert!(json.get(key).is_some(), "{key}");
    }

    assert_eq!(
        s.trash.restore(&s.chats, &s.uploads, &item.id),
        Ok(id.clone())
    );
    assert_eq!(files(&s.data), before, "every byte back where it was");
    assert!(s.trash.list().is_empty());
    assert_eq!(fs::read_dir(s.data.join("trash")).unwrap().count(), 0);
    assert_eq!(
        s.trash
            .move_chat(&s.chats, &s.uploads, "0123456789abcdef01234567"),
        Ok(false),
        "no such chat"
    );
}

#[test]
fn a_restore_never_overwrites_a_chat_or_file_that_came_back_meanwhile() {
    let s = setup();
    let id = chat(&s, "Kept");
    let up = upload(&s, "one", Some(&id));
    s.trash.move_chat(&s.chats, &s.uploads, &id).unwrap();
    let entry = s.trash.list()[0].id.clone();

    // A chat with the same id came back (from a backup or an import).
    assert!(
        s.chats
            .insert_new(
                &id,
                crate::data::s3_fixture::chat_text(&id, "Came back", &[]).as_bytes()
            )
            .unwrap()
    );
    let here = s.chats.raw_bytes(&id).unwrap().unwrap();
    assert_eq!(
        s.trash.restore(&s.chats, &s.uploads, &entry),
        Err(CHAT_EXISTS.to_owned())
    );
    assert_eq!(s.chats.raw_bytes(&id).unwrap().unwrap(), here);
    assert!(!s.uploads.has(&up), "its file stayed in the trash too");
    assert_eq!(s.trash.list().len(), 1, "the entry stays");
    let (done, refused) = s.trash.restore_all(&s.chats, &s.uploads);
    assert!(done.is_empty());
    assert_eq!(refused.len(), 1);
    assert!(refused[0].starts_with("Kept: "));

    // A different file with the same name: refused as well, nothing replaced.
    s.chats.move_out(&id, &s.data.join("aside.json")).unwrap();
    let txt = s.uploads.dir().join(format!("{up}.txt"));
    fs::write(&txt, "different").unwrap();
    fs::write(s.uploads.dir().join(format!("{up}.json")), "{}").unwrap();
    let e = s.trash.restore(&s.chats, &s.uploads, &entry).unwrap_err();
    assert!(e.contains("would replace a different file"), "{e}");
    assert_eq!(fs::read(&txt).unwrap(), b"different");
    assert!(s.chats.get(&id).unwrap().is_none());
}

#[test]
fn items_expire_after_thirty_days_at_start_up() {
    let s = setup();
    let id = chat(&s, "Old");
    upload(&s, "x", Some(&id));
    s.trash.move_chat(&s.chats, &s.uploads, &id).unwrap();
    let now = now_ms();
    let day = DAY_MS;
    assert_eq!(s.trash.list_at(now + day / 2)[0].days_left, 30);
    assert_eq!(s.trash.list_at(now + 29 * day + day / 2)[0].days_left, 1);
    assert_eq!(s.trash.list_at(now + 31 * day)[0].days_left, 0);
    assert_eq!(
        s.trash.recover_and_purge_at(&s.uploads, now + 29 * day),
        (0, 0)
    );
    assert_eq!(s.trash.list().len(), 1);
    assert_eq!(
        s.trash
            .recover_and_purge_at(&s.uploads, now + 30 * day + 1000),
        (0, 1)
    );
    assert!(s.trash.list().is_empty());
    assert_eq!(fs::read_dir(s.data.join("trash")).unwrap().count(), 0);
}

#[test]
fn a_delete_cut_short_is_undone_at_the_next_start() {
    let s = setup();
    let id = chat(&s, "Interrupted");
    let up = upload(&s, "mine", Some(&id));
    let before = files(&s.data);
    // The crash: the entry is written and the files moved, but the chat file never moved.
    let dir = s.data.join("trash").join("0b0b0b0b0b0b0b0b0b0b0b0b");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("entry.json"), json!({ "format": FORMAT, "version": 1, "chatId": id, "title": "Interrupted", "deletedAt": now_iso(), "uploads": [up] }).to_string()).unwrap();
    s.uploads.take_for_chat(&id, &dir.join("uploads")).unwrap();
    assert!(!s.uploads.has(&up));
    assert!(
        s.trash.list().is_empty(),
        "an unfinished entry is not shown"
    );

    assert_eq!(s.trash.recover_and_purge(&s.uploads), (1, 0));
    assert_eq!(
        files(&s.data),
        before,
        "the files are back, the chat never left"
    );
    assert!(!dir.exists());
}

#[test]
fn delete_permanently_empty_and_delete_all() {
    let s = setup();
    let ids: Vec<String> = (0..3).map(|n| chat(&s, &format!("Chat {n}"))).collect();
    upload(&s, "keep", None);
    assert_eq!(s.trash.move_all(&s.chats, &s.uploads), Ok(3));
    assert!(s.chats.ids().unwrap().is_empty());
    let items = s.trash.list();
    assert_eq!(items.len(), 3);

    s.trash.delete(&items[0].id).unwrap();
    assert_eq!(s.trash.list().len(), 2);
    assert!(
        s.trash
            .restore(&s.chats, &s.uploads, &items[0].id)
            .unwrap_err()
            .contains("no longer in the trash")
    );
    for bad in ["..", "../chats", "C:\\x", "", "0123"] {
        assert!(s.trash.delete(bad).is_err(), "{bad}");
        assert!(s.trash.restore(&s.chats, &s.uploads, bad).is_err(), "{bad}");
    }

    let (done, refused) = s.trash.restore_all(&s.chats, &s.uploads);
    assert_eq!((done.len(), refused.len()), (2, 0));
    assert!(done.iter().all(|d| ids.contains(d)));
    s.trash.move_all(&s.chats, &s.uploads).unwrap();
    assert!(
        s.trash.empty("empty trash").is_err(),
        "the exact words are needed"
    );
    assert!(s.trash.empty("").is_err());
    assert_eq!(s.trash.list().len(), 2);
    assert_eq!(s.trash.empty(EMPTY_CONFIRM), Ok(2));
    assert!(s.trash.list().is_empty());
    assert_eq!(
        fs::read_dir(s.uploads.dir()).unwrap().count(),
        2,
        "an unsent file (data and description) is not part of any chat"
    );
}
