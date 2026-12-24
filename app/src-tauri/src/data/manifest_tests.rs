//! The data manifest and migrations (S3): pure migrations, a snapshot first, and a failure or
//! an interruption puts every file back byte for byte.

use super::*;
use crate::data::s3_fixture::{self as fx, CHAT1, CHAT2};
use crate::test_support::TempDir;
use observatory_chats::JsonValue;

const CHAT3: &str = "c3c3c3c3c3c3c3c3c3c3c3c3";

fn manifest_value(paths: &AppPaths) -> Value {
    serde_json::from_slice(&fs::read(&paths.manifest).unwrap()).unwrap()
}

fn with_chats_at(v: u64) -> BTreeMap<String, u64> {
    let mut k = known();
    k.insert("chats".into(), v);
    k
}

fn snapshots(paths: &AppPaths) -> Vec<String> {
    fs::read_dir(&paths.backups)
        .map(|es| {
            es.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(SNAPSHOT_PREFIX))
                .collect()
        })
        .unwrap_or_default()
}

/// The state without the manifest (start-up refreshes its `writtenBy`).
fn files(paths: &AppPaths) -> BTreeMap<String, Vec<u8>> {
    let mut s = fx::state(&paths.data);
    s.remove("observatory-data.json");
    s
}

/// Adds `"migrated": true` (a pure change; the file's own version stays 1).
fn mark(v: JsonValue) -> Result<JsonValue, String> {
    let JsonValue::Object(mut o) = v else {
        return Err("not an object".into());
    };
    o.insert("migrated", true);
    Ok(JsonValue::Object(o))
}

/// Fails on CHAT3, after other files were already changed.
fn mark_but_fail_on_third(v: JsonValue) -> Result<JsonValue, String> {
    if v.as_object()
        .and_then(|o| o.get("id"))
        .and_then(JsonValue::as_str)
        == Some(CHAT3)
    {
        return Err("simulated failure".into());
    }
    mark(v)
}

fn bump_version(v: JsonValue) -> Result<JsonValue, String> {
    let JsonValue::Object(mut o) = v else {
        unreachable!()
    };
    o.insert("version", 2u64);
    Ok(JsonValue::Object(o))
}

fn add_line(t: String) -> Result<String, String> {
    Ok(format!("{t}Migrated.\n"))
}

const MARK: &[Migration] = &[Migration {
    store: "chats",
    from: 1,
    to: 2,
    transform: Transform::Json(mark),
}];

#[test]
fn a_missing_manifest_is_written_with_the_known_versions() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    fs::remove_file(&paths.manifest).unwrap();
    let before = fx::state(&paths.data);
    assert_eq!(prepare(&paths, &known(), MIGRATIONS), vec![]);
    let v = manifest_value(&paths);
    assert_eq!(v["format"], FORMAT);
    assert_eq!(
        v["stores"],
        json!({ "chats": 1, "settings": 1, "uploads": 1, "skills": 1, "trash": 1, "knowledge": 1, "workflows": 1, "memory": 1 })
    );
    assert_eq!(v["writtenBy"], env!("CARGO_PKG_VERSION"));
    assert_eq!(v["migrations"], json!([]));
    let mut after = fx::state(&paths.data);
    after.remove("observatory-data.json");
    assert_eq!(after, before, "nothing else changes");
    assert!(snapshots(&paths).is_empty(), "no migration, no snapshot");
}

fn chat_is_marked(paths: &AppPaths, id: &str) -> bool {
    let chat = observatory_chats::local_v1::decode_chat(
        &fs::read(paths.chats.join(format!("{id}.json"))).unwrap(),
    )
    .unwrap();
    chat.get("migrated") == Some(&JsonValue::Bool(true))
}

#[test]
fn a_missing_manifest_with_data_counts_as_the_oldest_version_and_is_migrated() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    fs::remove_file(&paths.manifest).unwrap();
    // Not "current": every store is taken to be at the oldest version.
    assert!(
        current(&paths).values().all(|v| *v == OLDEST),
        "{:?}",
        current(&paths)
    );
    let notices = prepare(&paths, &with_chats_at(2), MARK);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].title.contains("updated"), "{notices:?}");
    assert!(chat_is_marked(&paths, CHAT1) && chat_is_marked(&paths, CHAT2));
    let v = manifest_value(&paths);
    assert_eq!(v["stores"]["chats"], 2);
    assert_eq!(v["migrations"].as_array().unwrap().len(), 1);
    assert_eq!(
        snapshots(&paths).len(),
        1,
        "a snapshot first, as for any migration"
    );
    // Settled: the start after changes nothing.
    let after = fx::state(&paths.data);
    assert_eq!(prepare(&paths, &with_chats_at(2), MARK), vec![]);
    assert_eq!(fx::state(&paths.data), after);
}

#[test]
fn a_damaged_manifest_with_data_is_migrated_too() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    fs::write(&paths.manifest, "{half a manifest").unwrap();
    assert!(current(&paths).values().all(|v| *v == OLDEST));
    let notices = prepare(&paths, &with_chats_at(2), MARK);
    assert_eq!(notices.len(), 2, "{notices:?}");
    assert!(notices[0].title.contains("damaged"));
    assert!(notices[1].title.contains("updated"));
    assert!(chat_is_marked(&paths, CHAT1));
    assert_eq!(manifest_value(&paths)["stores"]["chats"], 2);
}

#[test]
fn a_first_start_with_no_data_takes_the_known_versions() {
    let tmp = TempDir::new();
    let paths = AppPaths::under(tmp.0.join("data"));
    fs::create_dir_all(&paths.data).unwrap();
    fs::create_dir_all(paths.data.join("logs")).unwrap(); // not state
    assert_eq!(current(&paths), known());
    assert_eq!(prepare(&paths, &with_chats_at(2), MARK), vec![]);
    assert_eq!(manifest_value(&paths)["stores"]["chats"], 2);
    assert!(
        snapshots(&paths).is_empty(),
        "nothing to migrate, no snapshot"
    );
}

#[test]
fn a_damaged_manifest_is_kept_aside_and_replaced() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    fs::write(&paths.manifest, "{half a manifest").unwrap();
    let notices = prepare(&paths, &known(), MIGRATIONS);
    assert_eq!(notices.len(), 1);
    assert!(notices[0].title.contains("damaged"));
    let aside: Vec<_> = fs::read_dir(&paths.data)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("observatory-data.damaged-")
        })
        .collect();
    assert_eq!(aside.len(), 1);
    assert_eq!(fs::read(aside[0].path()).unwrap(), b"{half a manifest");
    assert_eq!(manifest_value(&paths)["format"], FORMAT);
}

#[test]
fn a_newer_store_is_reported_and_nothing_is_converted_or_rewritten() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    fs::write(
        &paths.manifest,
        r#"{"format":"observatory-data","stores":{"chats":7}}"#,
    )
    .unwrap();
    let before = fx::state(&paths.data);
    let notices = prepare(&paths, &known(), MARK);
    assert_eq!(notices.len(), 1);
    assert!(notices[0].title.contains("newer version"), "{:?}", notices);
    assert!(notices[0].detail.contains("chats") && notices[0].detail.contains("read-only"));
    fx::same(&fx::state(&paths.data), &before); // not a byte changes, the manifest included
    // A version that is not a number counts as newer too.
    fs::write(
        &paths.manifest,
        r#"{"format":"observatory-data","stores":{"uploads":"x"}}"#,
    )
    .unwrap();
    assert!(
        prepare(&paths, &known(), MIGRATIONS)[0]
            .title
            .contains("newer")
    );
}

#[test]
fn a_migration_runs_after_a_snapshot_and_is_recorded_once() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let before = fx::state(&paths.data);
    let notices = prepare(&paths, &with_chats_at(2), MARK);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].title.contains("updated"));
    for rel in [
        format!("chats/{CHAT1}.json"),
        format!("chats/{CHAT2}.json"),
        format!("trash/{}/chat.json", fx::TRASH_ENTRY),
    ] {
        let chat = observatory_chats::local_v1::decode_chat(
            &fs::read(join_rel(&paths.data, &rel)).unwrap(),
        )
        .unwrap();
        assert_eq!(chat.get("migrated"), Some(&JsonValue::Bool(true)), "{rel}");
        assert_eq!(chat.version(), Some(1), "a LOCAL v1 file keeps version 1");
    }
    // Other stores are untouched.
    assert_eq!(fs::read(&paths.settings).unwrap(), before["settings.json"]);
    let v = manifest_value(&paths);
    assert_eq!(v["stores"]["chats"], 2);
    assert_eq!(v["migrations"].as_array().unwrap().len(), 1);
    assert_eq!(v["migrations"][0]["store"], "chats");
    // The snapshot is a full, verified backup of the data from before.
    let snaps = snapshots(&paths);
    assert_eq!(snaps.len(), 1);
    assert!(snaps[0].starts_with(SNAPSHOT_PREFIX));
    let snap = paths.backups.join(&snaps[0]);
    let checked = backup::check(&snap, &CheckOptions::default()).unwrap();
    assert_eq!(checked.manifest.kind, SNAPSHOT_PREFIX);
    assert_eq!(fx::state(&snap.join(backup::DATA_FOLDER)), before);
    assert!(!marker_path(&paths).exists());

    // Again: nothing to do, no second snapshot.
    let after = fx::state(&paths.data);
    assert_eq!(prepare(&paths, &with_chats_at(2), MARK), vec![]);
    assert_eq!(fx::state(&paths.data), after);
    assert_eq!(snapshots(&paths).len(), 1);
}

#[test]
fn a_migration_that_fails_part_way_puts_every_file_back_byte_for_byte() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    fx::write(
        &paths.chats.join(format!("{CHAT3}.json")),
        fx::chat_text(CHAT3, "Third", &[]),
    );
    let before = fx::state(&paths.data);
    let table = [Migration {
        store: "chats",
        from: 1,
        to: 2,
        transform: Transform::Json(mark_but_fail_on_third),
    }];
    let notices = prepare(&paths, &with_chats_at(2), &table);
    assert_eq!(notices.len(), 1);
    assert!(
        notices[0].title.contains("could not be updated"),
        "{notices:?}"
    );
    assert!(
        notices[0].detail.contains("simulated failure") && notices[0].detail.contains("put back")
    );
    fx::same(&fx::state(&paths.data), &before); // the two chats already changed came back exactly
    assert_eq!(manifest_value(&paths)["stores"]["chats"], 1);
    assert!(!marker_path(&paths).exists());
    assert_eq!(snapshots(&paths).len(), 1, "the snapshot is kept");
}

#[test]
fn a_migration_may_not_change_a_local_v1_files_version() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let before = fx::state(&paths.data);
    let table = [Migration {
        store: "chats",
        from: 1,
        to: 2,
        transform: Transform::Json(bump_version),
    }];
    let notices = prepare(&paths, &with_chats_at(2), &table);
    assert!(notices[0].detail.contains("own version"), "{notices:?}");
    fx::same(&fx::state(&paths.data), &before);
}

#[test]
fn a_file_from_a_newer_version_is_left_read_only_by_a_migration() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let newer = fx::chat_text(CHAT2, "Newer", &[]).replace("\"version\": 1", "\"version\": 2");
    fs::write(paths.chats.join(format!("{CHAT2}.json")), &newer).unwrap();
    let notices = prepare(&paths, &with_chats_at(2), MARK);
    assert!(notices[0].title.contains("updated"), "{notices:?}");
    assert_eq!(
        fs::read_to_string(paths.chats.join(format!("{CHAT2}.json"))).unwrap(),
        newer
    );
    let one = observatory_chats::local_v1::decode_chat(
        &fs::read(paths.chats.join(format!("{CHAT1}.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(one.get("migrated"), Some(&JsonValue::Bool(true)));
}

#[test]
fn text_migrations_change_skills_and_a_missing_step_changes_nothing() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let mut k = known();
    k.insert("skills".into(), 2);
    let table = [Migration {
        store: "skills",
        from: 1,
        to: 2,
        transform: Transform::Text(add_line),
    }];
    prepare(&paths, &k, &table);
    assert!(
        fs::read_to_string(paths.skills.join("writer/SKILL.md"))
            .unwrap()
            .ends_with("Migrated.\n")
    );

    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let before = fx::state(&paths.data);
    k.insert("skills".into(), 3);
    let notices = prepare(&paths, &k, &table);
    assert!(
        notices[0].detail.contains("no way to update skills"),
        "{notices:?}"
    );
    fx::same(&fx::state(&paths.data), &before);
    assert!(snapshots(&paths).is_empty());
}

#[test]
fn an_interrupted_migration_is_rolled_back_at_the_next_start() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let before = files(&paths);
    let snap = backup::write(
        &paths.data,
        &paths.backups,
        "pre-migration-x",
        SNAPSHOT_PREFIX,
        &known(),
        &NoLocks,
    )
    .unwrap();
    // The "crash": a marker, one chat changed, one trashed chat changed, one new chat.
    write_atomic(
        &marker_path(&paths),
        json!({ "snapshot": snap.folder, "stores": ["chats", "trash"] })
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    fs::write(
        paths.chats.join(format!("{CHAT1}.json")),
        fx::chat_text(CHAT1, "Half migrated", &[]),
    )
    .unwrap();
    fs::write(
        paths.trash.join(fx::TRASH_ENTRY).join("chat.json"),
        "changed",
    )
    .unwrap();
    fx::write(
        &paths.chats.join(format!("{CHAT3}.json")),
        fx::chat_text(CHAT3, "New", &[]),
    );
    let notices = prepare(&paths, &known(), MIGRATIONS);
    assert!(notices[0].title.contains("interrupted"), "{notices:?}");
    fx::same(&files(&paths), &before);
    assert!(!marker_path(&paths).exists());

    // A marker naming no usable snapshot: the owner is told, and nothing is touched.
    write_atomic(&marker_path(&paths), b"{}").unwrap();
    let notices = prepare(&paths, &known(), MIGRATIONS);
    assert!(notices[0].title.contains("could not be undone"));
    assert!(marker_path(&paths).exists());
    fx::same(&files(&paths), &before);
}
