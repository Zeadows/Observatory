//! Backups (D9): what goes in and what never does, verification by re-hashing, and every way a
//! damaged, tampered, partial or hostile backup is refused.

use super::*;
use crate::data::s3_fixture::{self as fx, CHAT1, UP1};
use crate::test_support::TempDir;
use observatory_chats::ChatStore;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn opts() -> CheckOptions {
    CheckOptions {
        allow_partial: false,
        known: fx::known(),
    }
}

/// A finished backup of the fixture: (temp root, data folder, backup folder).
fn backed_up() -> (TempDir, PathBuf, PathBuf) {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let out = tmp.0.join("out");
    let w = write(
        &paths.data,
        &out,
        "Observatory-backup-20261209-120000",
        "manual",
        &fx::known(),
        &NoLocks,
    )
    .unwrap();
    (tmp, paths.data, PathBuf::from(w.folder))
}

fn edit_manifest(dir: &Path, f: impl FnOnce(&mut serde_json::Value)) {
    let path = dir.join(MANIFEST_FILE);
    let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    f(&mut v);
    fs::write(&path, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
}

#[test]
fn a_backup_holds_exactly_the_state_byte_for_byte_and_verifies() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let before = fx::snapshot(&paths.data, &[]);
    let out = tmp.0.join("out");
    let w = write(
        &paths.data,
        &out,
        "Observatory-backup-20261209-120000",
        "manual",
        &fx::known(),
        &NoLocks,
    )
    .unwrap();
    assert!(w.verified);
    assert_eq!(w.name, "Observatory-backup-20261209-120000");
    assert_eq!(
        fx::snapshot(&paths.data, &[]),
        before,
        "backing up changes nothing"
    );

    let dir = PathBuf::from(&w.folder);
    let inside = fx::snapshot(&dir.join(DATA_FOLDER), &[]);
    assert_eq!(
        inside,
        fx::state(&paths.data),
        "every state file, byte for byte, and nothing else"
    );
    for rel in [
        format!("chats/{CHAT1}.json"),
        "chats/damaged/old.json".to_owned(),
        format!("uploads/{UP1}.txt"),
        format!("uploads/{}.json", fx::UP_UNSENT),
        "settings.json".to_owned(),
        "skills/writer/SKILL.md".to_owned(),
        "skills-audit.jsonl".to_owned(),
        format!("trash/{}/chat.json", fx::TRASH_ENTRY),
        format!("knowledge/{}/collection.json", fx::COLLECTION),
        format!("knowledge/{0}/{0}.json", fx::COLLECTION),
        format!("workflows/{}/workflow.json", fx::WORKFLOW),
        "workflows/picks.json".to_owned(),
        "memory/about.json".to_owned(),
        "observatory-data.json".to_owned(),
    ] {
        assert!(inside.contains_key(&rel), "{rel} is in the backup");
    }
    for rel in inside.keys() {
        assert!(
            !rel.starts_with("logs")
                && !rel.starts_with("exports")
                && !rel.starts_with("backups")
                && !rel.contains("credentials")
                && !rel.contains("lock")
                && !rel.ends_with(".tmp"),
            "{rel} must not be in a backup"
        );
    }
    let checked = check(&dir, &opts()).unwrap();
    let m = &checked.manifest;
    assert_eq!(
        (m.format.as_str(), m.format_version, m.kind.as_str()),
        (FORMAT, 1, "manual")
    );
    assert_eq!(m.app_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(m.files.len(), inside.len());
    for f in &m.files {
        assert_eq!(f.sha256, sha256_hex(&inside[&f.path]), "{}", f.path);
        assert_eq!(f.bytes, inside[&f.path].len() as u64);
    }
    assert_eq!(
        (
            m.counts.chats,
            m.counts.uploads,
            m.counts.skills,
            m.counts.trash,
            m.counts.knowledge,
            m.counts.workflows,
            m.counts.memory
        ),
        (2, 2, 1, 1, 1, 1, 1)
    );
    for name in [
        "logs",
        "exports",
        "observatory.lock",
        "credentials.json",
        "backups",
    ] {
        assert!(
            m.excluded.iter().any(|e| e == name),
            "{name} is listed as left out"
        );
    }
    assert!(!out.join(format!("{}{PARTIAL_SUFFIX}", w.name)).exists());
}

#[test]
fn a_second_backup_in_the_same_second_gets_its_own_folder() {
    let (tmp, data, first) = backed_up();
    let w = write(
        &data,
        &tmp.0.join("out"),
        "Observatory-backup-20261209-120000",
        "manual",
        &fx::known(),
        &NoLocks,
    )
    .unwrap();
    assert_ne!(PathBuf::from(&w.folder), first);
    assert!(w.name.ends_with("-2"), "{}", w.name);
}

#[test]
fn a_changed_byte_or_size_is_refused() {
    let (_tmp, _data, dir) = backed_up();
    let file = dir.join(DATA_FOLDER).join("settings.json");
    let original = fs::read(&file).unwrap();
    let mut changed = original.clone();
    changed[3] ^= 1;
    fs::write(&file, &changed).unwrap();
    let e = check(&dir, &opts()).unwrap_err();
    assert!(
        e.contains("settings.json does not match its checksum"),
        "{e}"
    );
    let mut longer = original.clone();
    longer.push(b' ');
    fs::write(&file, &longer).unwrap();
    assert!(
        check(&dir, &opts())
            .unwrap_err()
            .contains("does not match its checksum")
    );
    fs::write(&file, &original).unwrap();
    assert!(check(&dir, &opts()).is_ok());

    // A changed checksum in the manifest is caught the same way.
    edit_manifest(&dir, |v| {
        let f = v["files"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|f| f["path"] == "settings.json")
            .unwrap();
        f["sha256"] = json_str(&"0".repeat(64));
    });
    assert!(
        check(&dir, &opts())
            .unwrap_err()
            .contains("does not match its checksum")
    );
}

fn json_str(s: &str) -> serde_json::Value {
    serde_json::Value::String(s.to_owned())
}

#[test]
fn a_partial_or_incomplete_backup_is_refused() {
    let (tmp, _data, dir) = backed_up();
    // A missing file.
    let up = dir
        .join(DATA_FOLDER)
        .join("uploads")
        .join(format!("{UP1}.txt"));
    let bytes = fs::read(&up).unwrap();
    fs::remove_file(&up).unwrap();
    let e = check(&dir, &opts()).unwrap_err();
    assert!(
        e.contains("incomplete") && e.contains(&format!("uploads/{UP1}.txt")),
        "{e}"
    );
    fs::write(&up, &bytes).unwrap();
    // A file the manifest does not list.
    let extra = dir
        .join(DATA_FOLDER)
        .join("chats")
        .join("c3c3c3c3c3c3c3c3c3c3c3c3.json");
    fs::write(
        &extra,
        fx::chat_text("c3c3c3c3c3c3c3c3c3c3c3c3", "Sneaked in", &[]),
    )
    .unwrap();
    assert!(check(&dir, &opts()).unwrap_err().contains("does not list"));
    fs::remove_file(&extra).unwrap();
    // Never finished: the folder still has its .partial name.
    let partial = tmp.0.join("out").join(format!("x{PARTIAL_SUFFIX}"));
    fs::rename(&dir, &partial).unwrap();
    assert!(
        check(&partial, &opts())
            .unwrap_err()
            .contains("never finished")
    );
    assert!(
        check(
            &partial,
            &CheckOptions {
                allow_partial: true,
                known: fx::known()
            }
        )
        .is_ok()
    );
    fs::rename(&partial, &dir).unwrap();
    // No manifest.
    fs::remove_file(dir.join(MANIFEST_FILE)).unwrap();
    assert!(
        check(&dir, &opts())
            .unwrap_err()
            .contains("manifest.json is missing")
    );
    // A damaged manifest.
    fs::write(dir.join(MANIFEST_FILE), "{not json").unwrap();
    assert!(check(&dir, &opts()).unwrap_err().contains("damaged"));
    // Not a folder, or nothing there.
    assert!(check(&tmp.0.join("nowhere"), &opts()).is_err());
}

#[test]
fn paths_that_escape_or_are_not_state_are_refused_in_a_manifest() {
    let (_tmp, _data, dir) = backed_up();
    let original = fs::read(dir.join(MANIFEST_FILE)).unwrap();
    for bad in [
        "../outside.json",
        "chats/../../outside.json",
        "/chats/a1a1a1a1a1a1a1a1a1a1a1a1.json",
        "C:/Windows/win.ini",
        "C:\\Windows\\win.ini",
        "\\\\server\\share\\x.json",
        "//server/share/x.json",
        "chats\\..\\..\\x.json",
        "credentials.json",
        "logs/observatory.log",
        "exports/First.md",
        "observatory.lock",
        "chats/CON",
        "skills/a:b/SKILL.md",
        "skills/x /SKILL.md",
        "chats/a1a1a1a1a1a1a1a1a1a1a1a1.json.0a1b2c3d.tmp",
        "",
    ] {
        fs::write(dir.join(MANIFEST_FILE), &original).unwrap();
        edit_manifest(&dir, |v| v["files"][0]["path"] = json_str(bad));
        let e = check(&dir, &opts()).unwrap_err();
        assert!(e.contains("not allowed"), "{bad:?}: {e}");
    }
    // The same path twice (in any letter case) is refused too.
    fs::write(dir.join(MANIFEST_FILE), &original).unwrap();
    edit_manifest(&dir, |v| {
        let first = v["files"][0].clone();
        let mut upper = first.clone();
        upper["path"] = json_str(
            &first["path"]
                .as_str()
                .unwrap()
                .to_uppercase()
                .replace("CHATS", "chats")
                .replace(".JSON", ".json"),
        );
        v["files"].as_array_mut().unwrap().push(upper);
    });
    assert!(check(&dir, &opts()).is_err());
}

#[test]
fn a_newer_backup_format_or_store_version_is_refused() {
    let (_tmp, _data, dir) = backed_up();
    let original = fs::read(dir.join(MANIFEST_FILE)).unwrap();
    edit_manifest(&dir, |v| {
        v["formatVersion"] = serde_json::json!(FORMAT_VERSION + 1)
    });
    assert!(
        check(&dir, &opts())
            .unwrap_err()
            .contains("newer version of Observatory")
    );
    fs::write(dir.join(MANIFEST_FILE), &original).unwrap();
    edit_manifest(&dir, |v| v["stores"]["chats"] = serde_json::json!(99));
    let e = check(&dir, &opts()).unwrap_err();
    assert!(e.contains("chats saved by a newer version"), "{e}");
    fs::write(dir.join(MANIFEST_FILE), &original).unwrap();
    edit_manifest(&dir, |v| v["format"] = json_str("something-else"));
    assert!(
        check(&dir, &opts())
            .unwrap_err()
            .contains("not an Observatory backup")
    );
}

#[test]
fn a_chat_whose_inside_does_not_match_its_name_is_refused_even_with_good_hashes() {
    let (_tmp, _data, dir) = backed_up();
    let file = dir
        .join(DATA_FOLDER)
        .join("chats")
        .join(format!("{CHAT1}.json"));
    let other = fx::chat_text("c3c3c3c3c3c3c3c3c3c3c3c3", "Other", &[]);
    fs::write(&file, &other).unwrap();
    edit_manifest(&dir, |v| {
        let f = v["files"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|f| f["path"] == format!("chats/{CHAT1}.json"))
            .unwrap();
        f["sha256"] = json_str(&sha256_hex(other.as_bytes()));
        f["bytes"] = serde_json::json!(other.len());
    });
    assert!(
        check(&dir, &opts())
            .unwrap_err()
            .contains("does not match the file name")
    );
}

#[cfg(windows)]
#[test]
fn links_inside_a_backup_or_in_the_data_folder_are_never_followed() {
    let (tmp, data, dir) = backed_up();
    let secret = tmp.0.join("secret");
    fx::write(&secret.join("x.json"), "outside");
    // A junction inside the backup's data: refused.
    fx::junction(&dir.join(DATA_FOLDER).join("skills").join("evil"), &secret);
    assert!(check(&dir, &opts()).unwrap_err().contains("link"));
    // A junction in the data folder is left out of a new backup, with the reason.
    fx::junction(&data.join("skills").join("evil"), &secret);
    let w = write(
        &data,
        &tmp.0.join("out2"),
        "b",
        "manual",
        &fx::known(),
        &NoLocks,
    )
    .unwrap();
    assert!(
        w.skipped
            .iter()
            .any(|s| s.path == "skills/evil" && s.reason.contains("link")),
        "{:?}",
        w.skipped
    );
    let inside = fx::snapshot(&PathBuf::from(&w.folder).join(DATA_FOLDER), &[]);
    assert!(!inside.keys().any(|k| k.contains("evil")));
}

/// Copies chats under each chat's lock, as the app does.
struct ChatLocks(Arc<ChatStore>);

impl StoreLocks for ChatLocks {
    fn hold(
        &self,
        store: Store,
        rel: &str,
        copy: &mut dyn FnMut() -> io::Result<FileEntry>,
    ) -> io::Result<FileEntry> {
        match (
            store,
            rel.strip_prefix("chats/")
                .and_then(|n| n.strip_suffix(".json")),
        ) {
            (Store::Chats, Some(id)) if observatory_chats::is_valid_chat_id(id) => self
                .0
                .with_chat_lock(id, |_| copy())
                .map_err(|e| io::Error::other(e.to_string()))?,
            _ => copy(),
        }
    }

    fn hold_collections(&self, copy: &mut dyn FnMut()) {
        copy();
    }
}

#[test]
fn a_backup_taken_while_a_chat_keeps_changing_still_verifies() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let store = Arc::new(ChatStore::open(&paths.data).unwrap());
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let (store, stop) = (store.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut n = 0u64;
            while !stop.load(Ordering::SeqCst) {
                store
                    .update(CHAT1, |c| {
                        c.set_title(&format!("Title {n}"));
                        true
                    })
                    .unwrap();
                n += 1;
            }
            n
        })
    };
    for i in 0..5 {
        let w = write(
            &paths.data,
            &tmp.0.join("out"),
            &format!("b{i}"),
            "manual",
            &fx::known(),
            &ChatLocks(store.clone()),
        )
        .unwrap();
        let checked = check(Path::new(&w.folder), &opts()).unwrap();
        let chat = fs::read(
            Path::new(&w.folder)
                .join(DATA_FOLDER)
                .join("chats")
                .join(format!("{CHAT1}.json")),
        )
        .unwrap();
        assert!(
            observatory_chats::local_v1::decode_chat(&chat).is_ok(),
            "a whole chat, never half of one"
        );
        assert_eq!(checked.manifest.counts.chats, 2);
    }
    stop.store(true, Ordering::SeqCst);
    assert!(writer.join().unwrap() > 0);
}

#[test]
fn prune_keeps_the_newest_of_one_kind_and_clears_its_partials_only() {
    let tmp = TempDir::new();
    for n in [
        "pre-import-20261201-000000",
        "pre-import-20261202-000000",
        "pre-import-20261203-000000",
        "pre-import-x.partial",
        "pre-restore-20261201-000000",
        "Observatory-backup-1",
    ] {
        fs::create_dir_all(tmp.0.join(n)).unwrap();
    }
    prune(&tmp.0, "pre-import", 2);
    let mut left: Vec<String> = fs::read_dir(&tmp.0)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [
            "Observatory-backup-1",
            "pre-import-20261202-000000",
            "pre-import-20261203-000000",
            "pre-restore-20261201-000000"
        ]
    );
}

#[test]
fn stamps_and_sizes_read_plainly() {
    assert_eq!(stamp("2026-12-09T14:32:05.123Z"), "20261209-143205");
    assert_eq!(human_bytes(9), "9 bytes");
    assert_eq!(human_bytes(2048), "2.0 KB");
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}
