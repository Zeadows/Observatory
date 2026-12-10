//! Durable writes (S1a): a crash between the write and the rename, a real process killed
//! mid-save, failed writes, the start-up sweep of temporary files, damaged chats listed and
//! moved aside, and orphaned upload files. Temporary folders and synthetic data only.

use crate::fault::{self, Fault};
use crate::tests::{TempDir, chat_text, put};
use crate::*;
use std::fs;
use std::io;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const FIRST_SAVE_MARKER: &str = "crash-child-first-save";

fn temp_files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_temp_name(n))
        .collect();
    names.sort();
    names
}

fn ids(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{i:024x}")).collect()
}

#[test]
fn temp_names_are_recognised_exactly() {
    assert!(is_temp_name("0123.json.deadbeef.tmp"));
    assert!(is_temp_name("settings.json.0000abcd.tmp"));
    for not in [
        "a.json",
        ".deadbeef.tmp",
        "a.json.DEADBEEF.tmp",
        "a.json.deadbee.tmp",
        "a.json.deadbeef0.tmp",
        "a.json.deadbeef.tmp.json",
        "a.tmp",
    ] {
        assert!(!is_temp_name(not), "{not}");
    }
}

#[test]
fn a_crash_before_the_rename_leaves_every_chat_readable() {
    let tmp = TempDir::new("crash");
    let store = ChatStore::open(tmp.path()).unwrap();
    let chats: Vec<String> = (0..3)
        .map(|i| {
            let id = store.create("m").unwrap().id().to_owned();
            store
                .append_message(&id, Message::user(&format!("before {i}"), Vec::new()))
                .unwrap();
            id
        })
        .collect();
    let before: Vec<Vec<u8>> = chats
        .iter()
        .map(|id| store.raw_bytes(id).unwrap().unwrap())
        .collect();
    {
        let _crash = fault::inject(store.dir(), Fault::CrashBeforeRename);
        for id in &chats {
            let e = store
                .append_message(id, Message::user("after", Vec::new()))
                .unwrap_err();
            assert!(e.to_string().contains("simulated crash"), "{e}");
        }
    }
    // The temporary files a dying process would leave are there; the chats are untouched.
    assert_eq!(temp_files(store.dir()).len(), 3);
    let again = ChatStore::open(tmp.path()).unwrap(); // the next start
    assert_eq!(again.list().unwrap().len(), 3);
    assert!(again.damaged().unwrap().is_empty());
    for (id, bytes) in chats.iter().zip(&before) {
        assert_eq!(&again.raw_bytes(id).unwrap().unwrap(), bytes);
        assert!(again.get(id).unwrap().is_some());
    }
    // A young temporary file may belong to a save in progress: it is left alone.
    assert!(sweep_temp_files(again.dir(), Duration::from_secs(3600)).is_empty());
    let removed = sweep_temp_files(again.dir(), Duration::ZERO);
    assert_eq!(removed.len(), 3, "{removed:?}");
    assert!(temp_files(again.dir()).is_empty());
    // The chats are writable again.
    again
        .append_message(&chats[0], Message::user("after", Vec::new()))
        .unwrap();
}

#[test]
fn the_sweep_touches_nothing_but_old_temporary_files() {
    let tmp = TempDir::new("sweep");
    let dir = tmp.path();
    fs::write(dir.join("a.json"), "{}").unwrap();
    fs::write(dir.join("a.json.deadbeef.tmp"), "x").unwrap();
    fs::write(dir.join("notes.tmp"), "x").unwrap();
    // Windows names ignore case, so the upper-case look-alike gets its own stem.
    fs::write(dir.join("c.json.DEADBEEF.tmp"), "x").unwrap();
    fs::create_dir(dir.join("b.json.0badf00d.tmp")).unwrap(); // a folder: never removed
    fs::create_dir(dir.join("sub")).unwrap();
    fs::write(dir.join("sub").join("c.json.12345678.tmp"), "x").unwrap();
    assert_eq!(
        sweep_temp_files(dir, Duration::ZERO),
        vec!["a.json.deadbeef.tmp".to_owned()]
    );
    for kept in [
        "a.json",
        "notes.tmp",
        "c.json.DEADBEEF.tmp",
        "b.json.0badf00d.tmp",
        "sub/c.json.12345678.tmp",
    ] {
        assert!(dir.join(kept).exists(), "{kept}");
    }
    assert!(sweep_temp_files(&dir.join("missing"), Duration::ZERO).is_empty());
}

#[test]
fn a_failed_write_keeps_the_old_file_and_leaves_no_temporary_file() {
    for kind in [io::ErrorKind::StorageFull, io::ErrorKind::PermissionDenied] {
        let tmp = TempDir::new("full");
        let store = ChatStore::open(tmp.path()).unwrap();
        let id = store.create("m").unwrap().id().to_owned();
        let before = store.raw_bytes(&id).unwrap().unwrap();
        let e = {
            let _full = fault::inject(store.dir(), Fault::WriteFails(kind));
            store
                .append_message(&id, Message::user("x", Vec::new()))
                .unwrap_err()
        };
        let text = e.to_string();
        assert!(
            text.contains("not enough space") || text.contains("Access is denied"),
            "{text}"
        );
        assert!(matches!(e, ChatError::Io { ref source, .. } if source.kind() == kind));
        assert_eq!(store.raw_bytes(&id).unwrap().unwrap(), before);
        assert!(temp_files(store.dir()).is_empty());
    }
}

#[test]
fn a_read_only_chat_file_fails_to_save_with_the_reason() {
    // A real refusal from the file system, no fault injection: the file is read-only.
    let tmp = TempDir::new("readonlyfile");
    let store = ChatStore::open(tmp.path()).unwrap();
    let id = store.create("m").unwrap().id().to_owned();
    let file = store.dir().join(format!("{id}.json"));
    let mut perms = fs::metadata(&file).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&file, perms.clone()).unwrap();
    let result = store.append_message(&id, Message::user("x", Vec::new()));
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(&file, perms).unwrap();
    if cfg!(windows) {
        let e = result.unwrap_err();
        assert!(e.to_string().starts_with("Could not save"), "{e}");
        assert!(temp_files(store.dir()).is_empty());
    }
    assert_eq!(store.get(&id).unwrap().unwrap().messages().len(), {
        usize::from(!cfg!(windows))
    });
}

/// The child side of [`killing_the_process_mid_save_never_damages_a_chat`]: saves big chats
/// over and over until it is killed. Does nothing unless the parent started it.
#[test]
#[ignore = "run only as the child of killing_the_process_mid_save_never_damages_a_chat"]
fn crash_child_saves_until_killed() {
    let Some(dir) = std::env::var_os("OBSERVATORY_CRASH_CHILD_DIR") else {
        return;
    };
    let store = ChatStore::open(&dir).unwrap();
    let chats = ids(4);
    let mut n = 0u64;
    loop {
        for id in &chats {
            n += 1;
            store
                .update(id, |c| {
                    c.set_title(&format!("save {n}"));
                    true
                })
                .unwrap()
                .expect("the parent seeded every chat");
            if n == 1 {
                fs::write(Path::new(&dir).join(FIRST_SAVE_MARKER), b"").unwrap();
            }
        }
    }
}

fn wait_for_first_save(child: &mut Child, marker: &Path) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.try_wait()? {
            return Err(io::Error::other(format!(
                "the child exited before the first save was observed: {status}"
            )));
        }
        if marker.try_exists()? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the child did not complete its first save within 30 seconds",
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn killing_the_process_mid_save_never_damages_a_chat() {
    let tmp = TempDir::new("kill");
    let store = ChatStore::open(tmp.path()).unwrap();
    // Big enough (about 2 MB each) that a kill usually lands inside a write.
    let filler = "x".repeat(2_000_000);
    for id in ids(4) {
        let mut text = chat_text(&id, "2026-01-01T00:00:00.000Z", "start");
        text = text.replace(
            "\"messages\": []",
            &format!("\"messages\": [],\n  \"filler\": \"{filler}\""),
        );
        put(store.dir(), &id, &text);
    }
    let exe = std::env::current_exe().unwrap();
    let marker = tmp.path().join(FIRST_SAVE_MARKER);
    for wait_ms in [150u64, 260, 410, 530] {
        let mut child = Command::new(&exe)
            .args([
                "--exact",
                "durability_tests::crash_child_saves_until_killed",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("OBSERVATORY_CRASH_CHILD_DIR", tmp.path())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let first_save = wait_for_first_save(&mut child, &marker);
        if first_save.is_ok() {
            std::thread::sleep(Duration::from_millis(wait_ms));
        }
        // Reap the child even if waiting for its first save failed.
        let killed = child.kill();
        let exited = child.wait();
        first_save.unwrap();
        killed.unwrap();
        assert!(!exited.unwrap().success(), "the child exited successfully");
        fs::remove_file(&marker).unwrap();
        // Every chat reads, whole, after each kill.
        let again = ChatStore::open(tmp.path()).unwrap();
        assert!(again.damaged().unwrap().is_empty(), "after {wait_ms} ms");
        assert_eq!(again.list().unwrap().len(), 4, "after {wait_ms} ms");
        for id in ids(4) {
            let chat = again.get(&id).unwrap().unwrap();
            assert_eq!(
                chat.get("filler").and_then(JsonValue::as_str).map(str::len),
                Some(2_000_000)
            );
        }
    }
    // Confirm that at least one completed save is still visible on disk.
    let saved = ids(4)
        .iter()
        .filter(|id| store.get(id).unwrap().unwrap().title() != "start")
        .count();
    assert!(saved > 0, "the child never saved, so nothing was tested");
    // Whatever the kills left behind is swept on the next start.
    sweep_temp_files(store.dir(), Duration::ZERO);
    assert!(temp_files(store.dir()).is_empty());
}

#[test]
fn damaged_chats_are_listed_with_the_reason_and_moved_aside_on_request() {
    let tmp = TempDir::new("damagedlist");
    let store = ChatStore::open(tmp.path()).unwrap();
    let good = store.create("m").unwrap().id().to_owned();
    let names = ids(5);
    put(store.dir(), &names[0], "{ truncated");
    put(store.dir(), &names[1], "");
    put(
        store.dir(),
        &names[2],
        &chat_text(&names[3], "2026-01-01T00:00:00.000Z", "x"),
    );
    fs::create_dir(store.dir().join(format!("{}.json", names[4]))).unwrap();
    let damaged = store.damaged().unwrap();
    let files: Vec<&str> = damaged.iter().map(|d| d.file.as_str()).collect();
    assert_eq!(
        files,
        names
            .iter()
            .take(3)
            .chain(Some(&names[4]))
            .map(|n| format!("{n}.json"))
            .collect::<Vec<_>>()
    );
    assert!(
        damaged[0].reason.contains("not valid JSON"),
        "{:?}",
        damaged[0]
    );
    assert_eq!(damaged[0].bytes, 11);
    assert!(
        damaged[0]
            .modified
            .as_deref()
            .is_some_and(|m| m.ends_with('Z'))
    );
    assert!(damaged[2].reason.contains("does not match"));
    assert!(
        damaged[3].reason.starts_with("could not be read"),
        "{:?}",
        damaged[3]
    );
    assert_eq!(store.list().unwrap().len(), 1);

    // A readable chat, a bad name and a missing file are refused; nothing moves.
    assert!(store.move_aside(&format!("{good}.json")).is_err());
    assert!(store.move_aside("../settings.json").is_err());
    assert!(store.move_aside("ffffffffffffffffffffffff.json").is_err());
    assert!(store.dir().join(format!("{good}.json")).exists());

    let moved = store.move_aside(&format!("{}.json", names[0])).unwrap();
    assert_eq!(
        moved,
        store.damaged_dir().join(format!("{}.json", names[0]))
    );
    assert_eq!(fs::read_to_string(&moved).unwrap(), "{ truncated");
    // A second file with the same name never replaces the first copy.
    put(store.dir(), &names[0], "{ again");
    let second = store.move_aside(&format!("{}.json", names[0])).unwrap();
    assert_ne!(second, moved);
    assert_eq!(fs::read_to_string(&moved).unwrap(), "{ truncated");
    assert_eq!(fs::read_to_string(&second).unwrap(), "{ again");
    assert_eq!(store.damaged().unwrap().len(), 3);
    assert_eq!(
        store.list().unwrap().len(),
        1,
        "the good chat is unaffected"
    );
}

#[test]
fn an_upload_cut_short_never_blocks_a_reimport_and_its_file_is_moved_aside() {
    let tmp = TempDir::new("orphan");
    let source = TempDir::new("orphansrc");
    let id = "0123456789abcdef01234567";
    let meta = format!(
        "{{\n  \"version\": 1,\n  \"id\": \"{id}\",\n  \"name\": \"a.txt\",\n  \"kind\": \"text\",\n  \"format\": \"text\",\n  \"mime\": \"text/plain\",\n  \"size\": 5,\n  \"text\": \"hello\",\n  \"truncated\": false,\n  \"pages\": null,\n  \"width\": null,\n  \"height\": null,\n  \"createdAt\": \"2026-01-01T00:00:00.000Z\",\n  \"chatId\": \"aaaaaaaaaaaaaaaaaaaaaaaa\"\n}}"
    );
    fs::write(source.path().join(format!("{id}.json")), &meta).unwrap();
    fs::write(source.path().join(format!("{id}.txt")), "hello").unwrap();

    let uploads = UploadStore::open(tmp.path()).unwrap();
    // An earlier import died between the data file and its description: the process is gone,
    // so nothing removed the data file, and the description's rename never happened.
    fs::write(uploads.dir().join(format!("{id}.txt")), "hel").unwrap();
    fs::write(uploads.dir().join(format!("{id}.json.0badf00d.tmp")), "{").unwrap();
    sweep_temp_files(uploads.dir(), Duration::ZERO);
    assert!(!uploads.dir().join(format!("{id}.json")).exists());
    // The next import completes it instead of calling it "already here".
    let report = uploads.import_from(source.path()).unwrap();
    assert_eq!(report.imported, vec![id.to_owned()], "{report:?}");
    assert_eq!(
        fs::read_to_string(uploads.dir().join(format!("{id}.json"))).unwrap(),
        meta
    );
    assert_eq!(
        fs::read_to_string(uploads.dir().join(format!("{id}.txt"))).unwrap(),
        "hello",
        "the half-written data file was replaced by the whole one"
    );

    // A data file with no description at start-up is moved aside, not deleted.
    let lone = "1123456789abcdef01234567";
    fs::write(uploads.dir().join(format!("{lone}.png")), b"png").unwrap();
    assert!(
        uploads
            .move_orphans(Duration::from_secs(3600))
            .unwrap()
            .is_empty()
    );
    let moved = uploads.move_orphans(Duration::ZERO).unwrap();
    assert_eq!(moved, vec![format!("{lone}.png")]);
    assert_eq!(
        fs::read(uploads.dir().join("orphans").join(format!("{lone}.png"))).unwrap(),
        b"png"
    );
    // The imported upload (it has its description) stays where it is.
    assert!(uploads.dir().join(format!("{id}.txt")).exists());
    assert!(uploads.get(id).unwrap().is_some());
}

#[test]
fn a_save_that_would_pass_the_read_limit_is_refused_and_the_file_is_unchanged() {
    // S6a review: versions make files grow; a file over MAX_CHAT_FILE_BYTES would read as
    // damaged, drop off the list and be refused by backups, so it is never written.
    let tmp = TempDir::new("toolarge");
    let store = ChatStore::open(tmp.path()).unwrap();
    let id = store.create("m").unwrap().id().to_owned();
    let mib = 1024 * 1024;
    store
        .append_message(&id, Message::user(&"a".repeat(20 * mib), Vec::new()))
        .unwrap();
    let before = store.raw_bytes(&id).unwrap().unwrap();

    // Every save path goes through the check: a plain update…
    let err = store
        .append_message(&id, Message::user(&"b".repeat(13 * mib), Vec::new()))
        .unwrap_err();
    assert!(
        matches!(
            err,
            ChatError::TooLarge {
                versions: false,
                ..
            }
        ),
        "{err:?}"
    );
    let text = err.to_string();
    assert!(
        text.starts_with("This chat is too large to save more: it would be 34 MB")
            && text.contains("over the 32 MB limit for one chat. Start a new chat to carry on."),
        "{text}"
    );
    assert!(text.ends_with("Nothing in this chat was changed."));
    assert_eq!(store.raw_bytes(&id).unwrap().unwrap(), before);

    // …and a change that keeps a version (an edit).
    let err = store
        .update(&id, |c| {
            c.fork_at(0).unwrap();
            c.messages_mut()
                .push(Message::user(&"c".repeat(13 * mib), Vec::new()));
            true
        })
        .unwrap_err();
    assert!(
        matches!(err, ChatError::TooLarge { versions: true, .. }),
        "{err:?}"
    );
    assert!(
        err.to_string()
            .starts_with("This chat is too large to keep more versions")
    );
    assert_eq!(store.raw_bytes(&id).unwrap().unwrap(), before);

    // The chat still reads, lists and can be pinned (a small change still fits).
    assert!(store.get(&id).unwrap().is_some());
    assert!(store.list().unwrap().iter().any(|s| s.id == id));
    store.set_pinned(&id, true).unwrap();

    // An import never writes a file this build could not read back.
    let big = vec![b' '; (MAX_CHAT_FILE_BYTES + 1) as usize];
    let other = format!("{:024x}", 7);
    assert!(matches!(
        store.insert_new(&other, &big),
        Err(ChatError::TooLarge { .. })
    ));
    assert!(store.raw_bytes(&other).unwrap().is_none());
}
