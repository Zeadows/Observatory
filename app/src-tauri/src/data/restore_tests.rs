//! Restore (D9): a dry run that writes nothing, staging, applying at the next start after a
//! pre-restore backup, and rolling back after a failure or a crash at any step.

use super::*;
use crate::data::s3_fixture::{self as fx, CHAT1, CHAT2};
use crate::test_support::TempDir;
use std::cell::RefCell;

const CHAT3: &str = "c3c3c3c3c3c3c3c3c3c3c3c3";

/// The fixture backed up, then changed: CHAT1 edited, CHAT2 deleted, CHAT3 added.
/// Returns (temp, paths, backup folder, state of the backup, state after the change).
type Files = BTreeMap<String, Vec<u8>>;

fn changed_since_backup() -> (TempDir, AppPaths, PathBuf, Files, Files) {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let backed = fx::state(&paths.data);
    let w = backup::write(
        &paths.data,
        &tmp.0.join("elsewhere"),
        "Observatory-backup-1",
        "manual",
        &manifest::known(),
        &NoLocks,
    )
    .unwrap();
    fs::write(
        paths.chats.join(format!("{CHAT1}.json")),
        fx::chat_text(CHAT1, "Edited", &[("m1", "changed")]),
    )
    .unwrap();
    fs::remove_file(paths.chats.join(format!("{CHAT2}.json"))).unwrap();
    fx::write(
        &paths.chats.join(format!("{CHAT3}.json")),
        fx::chat_text(CHAT3, "Newer chat", &[]),
    );
    let now = fx::state(&paths.data);
    (tmp, paths, PathBuf::from(w.folder), backed, now)
}

/// Everything outside the state (logs, exports, the lock, credentials…). Leftovers inside the
/// state folders (a stale temporary file) are replaced with their folder.
fn not_state(paths: &AppPaths) -> BTreeMap<String, Vec<u8>> {
    fx::snapshot(&paths.data, &["backups", "restore"])
        .into_iter()
        .filter(|(rel, _)| {
            let top = rel.split('/').next().unwrap_or_default();
            !layout::STATE_FOLDERS.contains(&top) && layout::check_rel_path(rel).is_err()
        })
        .collect()
}

fn pre_restore_backups(paths: &AppPaths) -> Vec<PathBuf> {
    fs::read_dir(&paths.backups)
        .map(|es| {
            es.flatten()
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with(PRE_RESTORE_PREFIX)
                })
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_dry_run_reports_what_would_change_and_writes_nothing() {
    let (_tmp, paths, folder, _backed, now) = changed_since_backup();
    let everything = fx::snapshot(&paths.data, &[]);
    let source = fx::snapshot(&folder, &[]);
    let (checked, report) = dry_run(&paths, &folder).unwrap();
    assert_eq!(checked.dir, folder);
    fx::same(&fx::snapshot(&paths.data, &[]), &everything);
    fx::same(&fx::snapshot(&folder, &[]), &source);
    assert_eq!(fx::state(&paths.data), now);

    assert_eq!(report["kind"], "manual");
    assert_eq!(report["counts"]["chats"], 2);
    let chats = &report["chats"];
    assert_eq!(
        chats["replaced"]["items"],
        json!([{ "id": CHAT1, "title": "Edited" }])
    );
    assert_eq!(
        chats["added"]["items"],
        json!([{ "id": CHAT2, "title": "Second" }])
    );
    assert_eq!(
        chats["removed"]["items"],
        json!([{ "id": CHAT3, "title": "Newer chat" }])
    );
    let row = report["stores"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["store"] == "chats")
        .unwrap();
    assert_eq!(
        (
            row["replaced"].as_u64(),
            row["added"].as_u64(),
            row["removed"].as_u64()
        ),
        (Some(1), Some(1), Some(1))
    );
    let settings = report["stores"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["store"] == "settings")
        .unwrap();
    assert_eq!(settings["same"], 1);
    assert!(
        report["excludedHere"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e == "credentials.json")
    );
}

#[test]
fn a_damaged_backup_is_refused_before_anything_is_staged() {
    let (_tmp, paths, folder, _backed, _now) = changed_since_backup();
    fs::write(
        folder.join(backup::DATA_FOLDER).join("settings.json"),
        "tampered",
    )
    .unwrap();
    assert!(
        dry_run(&paths, &folder)
            .unwrap_err()
            .contains("settings.json")
    );
    assert!(pending(&paths).is_none());
}

#[test]
fn a_staged_restore_is_applied_at_the_next_start_byte_for_byte() {
    let (_tmp, paths, folder, backed, now) = changed_since_backup();
    let others = not_state(&paths);
    let (checked, _) = dry_run(&paths, &folder).unwrap();
    let staged = stage(&paths, &checked, &checked.manifest_sha256).unwrap();
    assert_eq!(
        staged["files"].as_u64(),
        Some(checked.manifest.files.len() as u64)
    );
    assert!(pending(&paths).is_some());
    assert_eq!(
        fx::state(&paths.data),
        now,
        "staging changes nothing in use"
    );
    // The backup can even go away now: the staged copy is what is applied.
    fs::remove_dir_all(&folder).unwrap();

    let notices = apply_at_start(&paths);
    assert_eq!(notices.len(), 1);
    assert!(notices[0].title.contains("Restored"), "{notices:?}");
    fx::same(&fx::state(&paths.data), &backed);
    fx::same(&not_state(&paths), &others); // logs, exports, the lock and the rest are untouched
    assert!(pending(&paths).is_none());
    assert!(!paths.restore.join("staged").exists() && !paths.restore.join("journal.json").exists());
    // The data from before the restore was backed up first.
    let pre = pre_restore_backups(&paths);
    assert_eq!(pre.len(), 1);
    let pre_checked = backup::check(&pre[0], &CheckOptions::default()).unwrap();
    assert_eq!(pre_checked.manifest.kind, PRE_RESTORE_PREFIX);
    fx::same(&fx::state(&pre[0].join(backup::DATA_FOLDER)), &now);
    // Nothing more at the start after.
    assert_eq!(apply_at_start(&paths), vec![]);
}

#[test]
fn a_failure_while_applying_rolls_everything_back() {
    for at in [
        Step::MoveAside("chats".into()),
        Step::Place("settings.json".into()),
        Step::Place("uploads".into()),
        Step::Verified,
        Step::SafetyState,
        Step::Commit,
    ] {
        let (_tmp, paths, folder, _backed, now) = changed_since_backup();
        let (checked, _) = dry_run(&paths, &folder).unwrap();
        stage(&paths, &checked, &checked.manifest_sha256).unwrap();
        let hook = |s: &Step| {
            if *s == at {
                Err(Stop::Fail("simulated failure".into()))
            } else {
                Ok(())
            }
        };
        let notices = apply_with(&paths, &hook);
        assert!(
            notices[0].title.contains("could not be finished"),
            "{at:?}: {notices:?}"
        );
        assert!(notices[0].detail.contains("simulated failure"));
        fx::same(&fx::state(&paths.data), &now);
        assert!(!paths.restore.join("journal.json").exists());
        assert!(
            pending(&paths).is_none(),
            "a failed restore is not tried again"
        );
    }
}

#[test]
fn a_crash_at_any_step_is_rolled_back_at_the_next_start() {
    // Find every step a restore goes through.
    let steps = {
        let (_tmp, paths, folder, _backed, _now) = changed_since_backup();
        let (checked, _) = dry_run(&paths, &folder).unwrap();
        stage(&paths, &checked, &checked.manifest_sha256).unwrap();
        let seen = RefCell::new(Vec::new());
        apply_with(&paths, &|s: &Step| {
            seen.borrow_mut().push(s.clone());
            Ok(())
        });
        seen.into_inner()
    };
    assert!(steps.len() >= 8, "{steps:?}");
    assert_eq!(
        steps[steps.len() - 5..],
        [
            Step::Verified,
            Step::SafetyState,
            Step::Commit,
            Step::Committed,
            Step::RollbackRemoved
        ],
        "the commit point and the tidying come last, in this order"
    );
    // Up to the commit point a crash rolls back; after it, the next start finishes the
    // tidying (see `a_crash_after_the_commit_point_finishes_the_restore`).
    let before_commit = steps.iter().position(|s| *s == Step::Committed).unwrap();
    for at in steps.into_iter().take(before_commit) {
        let (_tmp, paths, folder, _backed, now) = changed_since_backup();
        let (checked, _) = dry_run(&paths, &folder).unwrap();
        stage(&paths, &checked, &checked.manifest_sha256).unwrap();
        let hook = |s: &Step| if *s == at { Err(Stop::Crash) } else { Ok(()) };
        assert_eq!(apply_with(&paths, &hook), vec![], "{at:?}");
        assert!(paths.restore.join("journal.json").exists(), "{at:?}");
        // A new restore can't be staged or cancelled over a half-applied one.
        assert!(stage(&paths, &checked, &checked.manifest_sha256).is_err());
        assert!(cancel(&paths).is_err());

        let notices = apply_at_start(&paths);
        assert!(
            notices[0].title.contains("interrupted"),
            "{at:?}: {notices:?}"
        );
        fx::same(&fx::state(&paths.data), &now);
        assert!(!paths.restore.join("journal.json").exists());
        assert_eq!(apply_at_start(&paths), vec![], "{at:?}: settled");
    }
}

#[test]
fn a_rollback_cut_short_finishes_on_the_start_after() {
    let (_tmp, paths, folder, _backed, now) = changed_since_backup();
    let (checked, _) = dry_run(&paths, &folder).unwrap();
    stage(&paths, &checked, &checked.manifest_sha256).unwrap();
    apply_with(&paths, &|s: &Step| {
        if *s == Step::Verified {
            Err(Stop::Crash)
        } else {
            Ok(())
        }
    });
    // Part of the rollback happened (one folder already moved back), then another crash.
    let aside = paths.restore.join("rollback");
    fs::remove_dir_all(paths.data.join("chats")).unwrap();
    fs::rename(aside.join("chats"), paths.data.join("chats")).unwrap();
    let notices = apply_at_start(&paths);
    assert!(notices[0].title.contains("interrupted"), "{notices:?}");
    fx::same(&fx::state(&paths.data), &now);
}

#[test]
fn a_staged_restore_can_be_cancelled_and_a_tampered_one_is_never_applied() {
    let (_tmp, paths, folder, _backed, now) = changed_since_backup();
    let (checked, _) = dry_run(&paths, &folder).unwrap();
    stage(&paths, &checked, &checked.manifest_sha256).unwrap();
    assert_eq!(cancel(&paths), Ok(true));
    assert_eq!(cancel(&paths), Ok(false));
    assert_eq!(apply_at_start(&paths), vec![]);
    assert_eq!(fx::state(&paths.data), now);

    stage(&paths, &checked, &checked.manifest_sha256).unwrap();
    let staged_file = paths
        .restore
        .join("staged")
        .join(backup::DATA_FOLDER)
        .join("settings.json");
    fs::write(&staged_file, "changed after staging").unwrap();
    let notices = apply_at_start(&paths);
    assert!(notices[0].title.contains("not applied"), "{notices:?}");
    assert_eq!(fx::state(&paths.data), now);
    assert!(pending(&paths).is_none());
    assert!(
        pre_restore_backups(&paths).is_empty(),
        "nothing was started"
    );
}

#[test]
fn an_older_backup_without_a_data_manifest_is_migrated_after_the_restore() {
    // A backup made before the data manifest existed: the data has no observatory-data.json.
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    fs::remove_file(&paths.manifest).unwrap();
    let w = backup::write(
        &paths.data,
        &tmp.0.join("elsewhere"),
        "Observatory-backup-old",
        "manual",
        &manifest::known(),
        &NoLocks,
    )
    .unwrap();
    // Since then the data was migrated (here: written with a current manifest).
    assert_eq!(manifest::prepare(&paths, &manifest::known(), &[]), vec![]);
    assert!(paths.manifest.exists());

    let (checked, _) = dry_run(&paths, Path::new(&w.folder)).unwrap();
    stage(&paths, &checked, &checked.manifest_sha256).unwrap();
    let notices = apply_at_start(&paths);
    assert!(notices[0].title.contains("Restored"), "{notices:?}");
    assert!(!paths.manifest.exists(), "the backup had no manifest");

    // The start-up step after the restore: the restored data is not taken as current.
    fn mark(v: observatory_chats::JsonValue) -> Result<observatory_chats::JsonValue, String> {
        let observatory_chats::JsonValue::Object(mut o) = v else {
            return Err("not an object".into());
        };
        o.insert("migrated", true);
        Ok(observatory_chats::JsonValue::Object(o))
    }
    let table = [manifest::Migration {
        store: "chats",
        from: 1,
        to: 2,
        transform: manifest::Transform::Json(mark),
    }];
    let mut known = manifest::known();
    known.insert("chats".into(), 2);
    let notices = manifest::prepare(&paths, &known, &table);
    assert!(notices[0].title.contains("updated"), "{notices:?}");
    let chat = observatory_chats::local_v1::decode_chat(
        &fs::read(paths.chats.join(format!("{CHAT1}.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(
        chat.get("migrated"),
        Some(&observatory_chats::JsonValue::Bool(true))
    );
}

#[test]
fn only_the_backup_the_owner_saw_is_staged_and_applied() {
    let (_tmp, paths, folder, _backed, now) = changed_since_backup();
    let (checked, report) = dry_run(&paths, &folder).unwrap();
    assert_eq!(report["manifestSha256"], checked.manifest_sha256.as_str());
    assert_eq!(checked.manifest_sha256.len(), 64);

    // Another report's value is refused, and nothing is staged.
    assert_eq!(
        stage(&paths, &checked, &"0".repeat(64)),
        Err(CHANGED_SINCE_CHECK.to_owned())
    );
    assert!(pending(&paths).is_none() && !paths.restore.join("staged").exists());

    // The backup replaced after the check by another complete, valid backup (different
    // content, consistent manifest): a fresh check passes, but it is not what was seen.
    fs::remove_dir_all(&folder).unwrap();
    fs::write(
        paths.settings.as_path(),
        "{\"version\":1,\"theme\":\"light\"}",
    )
    .unwrap();
    backup::write(
        &paths.data,
        folder.parent().unwrap(),
        folder.file_name().unwrap().to_str().unwrap(),
        "manual",
        &manifest::known(),
        &NoLocks,
    )
    .unwrap();
    let again = backup::check(&folder, &options()).unwrap();
    assert_ne!(again.manifest_sha256, checked.manifest_sha256);
    assert_eq!(
        stage(&paths, &again, &checked.manifest_sha256),
        Err(CHANGED_SINCE_CHECK.to_owned())
    );
    assert!(pending(&paths).is_none());

    // Staged, then pending.json no longer names that manifest: not applied.
    let staged = stage(&paths, &again, &again.manifest_sha256).unwrap();
    assert_eq!(staged["manifestSha256"], again.manifest_sha256.as_str());
    let mut p = pending(&paths).unwrap();
    p["manifestSha256"] = json!("f".repeat(64));
    fs::write(paths.restore.join("pending.json"), p.to_string()).unwrap();
    let before = fx::state(&paths.data);
    let notices = apply_at_start(&paths);
    assert!(notices[0].title.contains("not applied"), "{notices:?}");
    assert_eq!(fx::state(&paths.data), before);
    assert_ne!(before, now, "settings were changed above");
    assert!(pre_restore_backups(&paths).is_empty());
}

fn names_in(dir: &Path, prefix: &str) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .map(|es| {
            es.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(prefix))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn a_crash_after_the_commit_point_finishes_the_restore() {
    for at in [Step::Committed, Step::RollbackRemoved] {
        let (_tmp, paths, folder, backed, _now) = changed_since_backup();
        let (checked, _) = dry_run(&paths, &folder).unwrap();
        stage(&paths, &checked, &checked.manifest_sha256).unwrap();
        let hook = |s: &Step| if *s == at { Err(Stop::Crash) } else { Ok(()) };
        assert_eq!(apply_with(&paths, &hook), vec![], "{at:?}");
        let journal: Value =
            serde_json::from_slice(&fs::read(paths.restore.join("journal.json")).unwrap()).unwrap();
        assert_eq!(journal["phase"], "committed", "{at:?}");
        // The rollback copy is gone only after the commit point, and before the journal.
        assert_eq!(
            paths.restore.join("rollback").exists(),
            at == Step::Committed,
            "{at:?}"
        );
        // Staging or cancelling waits for the start that finishes it.
        assert!(stage(&paths, &checked, &checked.manifest_sha256).is_err());
        assert!(cancel(&paths).is_err());

        let notices = apply_at_start(&paths);
        assert!(notices[0].title.contains("finished"), "{at:?}: {notices:?}");
        fx::same(&fx::state(&paths.data), &backed); // the restore stands, nothing rolled back
        assert!(!paths.restore.join("journal.json").exists());
        assert!(!paths.restore.join("rollback").exists());
        assert!(!paths.restore.join("staged").exists());
        assert!(names_in(&paths.restore, LEFTOVER_PREFIX).is_empty());
        assert_eq!(apply_at_start(&paths), vec![], "{at:?}: settled");
    }
}

/// Review S3: a rollback folder left without a journal (an older build removed the journal
/// first and was cut off, or deleting the folder failed). A later restore that fails must put
/// back the data from just before *it*, not the leftover's older data.
#[test]
fn a_leftover_rollback_folder_is_set_aside_never_used_or_deleted() {
    for outcome in ["fail", "crash"] {
        let (_tmp, paths, folder, _backed, now) = changed_since_backup();
        // The leftover: an older copy of the chats and settings, and no journal.
        let leftover = paths.restore.join("rollback");
        fx::write(
            &leftover.join(format!("chats/{CHAT3}.json")),
            fx::chat_text(CHAT3, "Old leftover chat", &[]),
        );
        fx::write(
            &leftover.join("settings.json"),
            "{\"version\":1,\"theme\":\"old\"}",
        );
        let leftover_files = fx::snapshot(&leftover, &[]);
        assert!(!paths.restore.join("journal.json").exists());

        let (checked, _) = dry_run(&paths, &folder).unwrap();
        stage(&paths, &checked, &checked.manifest_sha256).unwrap();
        let at = Step::Place("settings.json".into());
        let notices = apply_with(&paths, &|s: &Step| {
            if *s != at {
                Ok(())
            } else if outcome == "fail" {
                Err(Stop::Fail("simulated failure".into()))
            } else {
                Err(Stop::Crash)
            }
        });
        // Set aside before the journal was written, and said so.
        assert!(notices[0].title.contains("earlier restore"), "{notices:?}");
        if outcome == "crash" {
            assert_eq!(notices.len(), 1);
            assert!(apply_at_start(&paths)[0].title.contains("interrupted"));
        } else {
            assert!(
                notices[1].title.contains("could not be finished"),
                "{notices:?}"
            );
        }
        // The data is exactly as before this restore: nothing of the leftover came back.
        fx::same(&fx::state(&paths.data), &now);
        assert!(!paths.restore.join("journal.json").exists());
        assert!(!paths.restore.join("rollback").exists());
        let set_aside = names_in(&paths.restore, LEFTOVER_PREFIX);
        assert_eq!(set_aside.len(), 1, "{set_aside:?}");
        fx::same(
            &fx::snapshot(&paths.restore.join(&set_aside[0]), &[]),
            &leftover_files,
        );
        // Later starts leave it alone.
        assert_eq!(apply_at_start(&paths), vec![]);
        assert_eq!(names_in(&paths.restore, LEFTOVER_PREFIX), set_aside);
    }
}

#[test]
fn a_leftover_rollback_folder_is_set_aside_at_a_plain_start_and_a_restore_still_works() {
    let (_tmp, paths, folder, backed, _now) = changed_since_backup();
    fx::write(&paths.restore.join("rollback/chats/note.txt"), "keep me");
    let notices = apply_at_start(&paths);
    assert_eq!(notices.len(), 1);
    assert!(notices[0].title.contains("earlier restore"), "{notices:?}");
    let set_aside = names_in(&paths.restore, LEFTOVER_PREFIX);
    assert_eq!(
        fs::read(paths.restore.join(&set_aside[0]).join("chats/note.txt")).unwrap(),
        b"keep me"
    );
    // Another leftover later gets its own folder; the first is untouched.
    fx::write(&paths.restore.join("rollback/x.txt"), "second");
    let (checked, _) = dry_run(&paths, &folder).unwrap();
    stage(&paths, &checked, &checked.manifest_sha256).unwrap();
    let notices = apply_at_start(&paths);
    assert_eq!(notices.len(), 2, "{notices:?}");
    assert!(notices[1].title.contains("Restored"), "{notices:?}");
    fx::same(&fx::state(&paths.data), &backed);
    assert_eq!(names_in(&paths.restore, LEFTOVER_PREFIX).len(), 2);
}

/// Review S3: files in the replaced folders that are not Observatory's data are not in any
/// backup, so the restore keeps them in restore\kept-<time> and the check lists them first.
#[test]
fn files_that_are_not_data_are_listed_by_the_check_and_kept_by_the_restore() {
    let (_tmp, paths, folder, backed, _now) = changed_since_backup();
    fx::write(&paths.chats.join("my notes.txt"), "notes");
    fx::write(&paths.data.join("uploads/extra/readme.md"), "readme");
    let tmp_name = format!("chats/{CHAT1}.json.0a1b2c3d.tmp"); // from the fixture
    let (checked, report) = dry_run(&paths, &folder).unwrap();
    let listed: Vec<&str> = report["keptAside"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(
        listed,
        vec![
            tmp_name.as_str(),
            "chats/my notes.txt",
            "uploads/extra/readme.md"
        ]
    );
    assert_eq!(report["keptAside"]["total"], 3);

    stage(&paths, &checked, &checked.manifest_sha256).unwrap();
    let notices = apply_at_start(&paths);
    assert!(notices[0].title.contains("Restored"), "{notices:?}");
    assert!(notices[0].detail.contains("3 other files"), "{notices:?}");
    fx::same(&fx::state(&paths.data), &backed);
    let kept = names_in(&paths.restore, KEPT_PREFIX);
    assert_eq!(kept.len(), 1);
    assert!(notices[0].detail.contains(&kept[0]));
    let dir = paths.restore.join(&kept[0]);
    assert_eq!(fs::read(dir.join("chats/my notes.txt")).unwrap(), b"notes");
    assert_eq!(
        fs::read(dir.join("uploads/extra/readme.md")).unwrap(),
        b"readme"
    );
    assert_eq!(fs::read(join_rel(&dir, &tmp_name)).unwrap(), b"half");
    assert!(!paths.chats.join("my notes.txt").exists());
    assert!(!paths.restore.join("rollback").exists());
}

/// A rollback copy that can't be removed or set aside (a file in it held open): the journal
/// stays `committed`, so the next start finishes the tidying instead of leaving the folder
/// behind with no journal.
#[cfg(windows)]
#[test]
fn a_rollback_copy_that_cannot_be_removed_keeps_the_journal_until_it_can() {
    use std::os::windows::fs::OpenOptionsExt;
    let (_tmp, paths, folder, backed, _now) = changed_since_backup();
    let (checked, _) = dry_run(&paths, &folder).unwrap();
    stage(&paths, &checked, &checked.manifest_sha256).unwrap();
    let held = RefCell::new(None);
    let notices = apply_with(&paths, &|s: &Step| {
        if *s == Step::Committed {
            let f = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(paths.restore.join("rollback").join("settings.json"))
                .unwrap();
            *held.borrow_mut() = Some(f);
        }
        Ok(())
    });
    assert!(notices[0].title.contains("Restored"), "{notices:?}");
    assert!(notices[0].detail.contains("tries again"), "{notices:?}");
    assert!(paths.restore.join("journal.json").exists());
    assert!(paths.restore.join("rollback").exists());
    drop(held.into_inner());
    fx::same(&fx::state(&paths.data), &backed);

    let notices = apply_at_start(&paths);
    assert!(notices[0].title.contains("finished"), "{notices:?}");
    fx::same(&fx::state(&paths.data), &backed);
    assert!(!paths.restore.join("journal.json").exists());
    assert!(!paths.restore.join("rollback").exists());
}

/// M3: Undo records and search vectors are not in a backup, and a restore leaves the ones on
/// this PC exactly as they were (it neither brings old ones back nor deletes current ones).
#[test]
fn undo_records_and_search_vectors_are_left_out_of_backups_and_kept_by_a_restore() {
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let task = "0123456789abcdef01234567";
    fx::write(&paths.checkpoints.join(task).join("task.json"), "{}");
    fx::write(&paths.checkpoints.join(task).join("1.before"), "old source");
    let vectors = paths
        .workspace_embeddings
        .join(format!("{}.json", "a".repeat(64)));
    fx::write(&vectors, "{\"version\":2}");
    let w = backup::write(
        &paths.data,
        &tmp.0.join("elsewhere"),
        "Observatory-backup-1",
        "manual",
        &manifest::known(),
        &NoLocks,
    )
    .unwrap();
    let folder = PathBuf::from(w.folder);
    let copied = fx::snapshot(&folder.join(backup::DATA_FOLDER), &[]);
    assert!(
        copied
            .keys()
            .all(|rel| !rel.starts_with("checkpoints") && !rel.starts_with("workspace-embeddings")),
        "{:?}",
        copied.keys().collect::<Vec<_>>()
    );

    // Changed after the backup: a newer Undo record.
    fx::write(&paths.checkpoints.join(task).join("2.before"), "newer");
    let (checked, _) = dry_run(&paths, &folder).unwrap();
    stage(&paths, &checked, &checked.manifest_sha256).unwrap();
    let notices = apply_at_start(&paths);
    assert!(notices[0].title.contains("Restored"), "{notices:?}");
    assert_eq!(
        fs::read(paths.checkpoints.join(task).join("1.before")).unwrap(),
        b"old source"
    );
    assert_eq!(
        fs::read(paths.checkpoints.join(task).join("2.before")).unwrap(),
        b"newer"
    );
    assert_eq!(fs::read(&vectors).unwrap(), b"{\"version\":2}");
}

/// H9 review: a restore never rolls back the record of changes from another computer. The
/// backup's trust was given before a later change, so it asks again; a step cut off by a
/// crash before the restore is still checked at launch.
#[test]
fn a_restore_keeps_the_record_of_changes_from_another_computer() {
    use crate::permissions::mode;
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let project = tmp.0.join("app");
    fs::create_dir_all(&project).unwrap();
    let folders = [project.to_str().unwrap().to_owned()];
    {
        let store = observatory_chats::SettingsStore::open(&paths.data).unwrap();
        store
            .update(|s| mode::grant_trust(s, "cargo", &project))
            .unwrap();
        assert!(mode::project_is_trusted(
            &store.get().unwrap(),
            "cargo",
            &project
        ));
    }
    let w = backup::write(
        &paths.data,
        &tmp.0.join("elsewhere"),
        "Observatory-backup-1",
        "manual",
        &manifest::known(),
        &NoLocks,
    )
    .unwrap();
    {
        // Another computer's step starts, and the app stops before it finishes.
        let store = observatory_chats::SettingsStore::open(&paths.data).unwrap();
        store
            .update(|s| {
                mode::begin_remote_change(s, &folders);
            })
            .unwrap();
    }
    let (checked, _) = dry_run(&paths, Path::new(&w.folder)).unwrap();
    stage(&paths, &checked, &checked.manifest_sha256).unwrap();
    let notices = apply_at_start(&paths);
    assert!(notices[0].title.contains("Restored"), "{notices:?}");

    let store = observatory_chats::SettingsStore::open(&paths.data).unwrap();
    let settings = store.get().unwrap();
    assert_eq!(mode::change_generation(&settings), 1);
    assert!(mode::remote_step_running(&settings));
    assert_eq!(
        mode::trusted_projects(&settings).len(),
        1,
        "the backup's entry"
    );
    assert!(!mode::project_is_trusted(&settings, "cargo", &project));
    assert!(mode::changed_remotely(&settings, &project));
    // Launch's check: the step is handled and the old entry goes, its note stays.
    mode::recheck_store_at_launch(&store).unwrap();
    let settings = store.get().unwrap();
    assert!(!mode::remote_step_running(&settings));
    assert!(mode::trusted_projects(&settings).is_empty());
    assert!(mode::changed_remotely(&settings, &project));
}

/// D20: the backup has one plug-in and this PC another. After the restore only this PC's own is
/// there: a backup never brings a program, not even a switched-off one.
#[test]
fn a_restore_keeps_this_pcs_plugins_and_never_brings_one() {
    use crate::mcp::{config, seal::SealKey, tests as plugin};
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let key = SealKey::new(paths.plugins_key.clone());
    let program = plugin::fake_program(&tmp.0);
    let set = |id: &str| {
        observatory_chats::SettingsStore::open(&paths.data)
            .unwrap()
            .update(|s| config::store(s, &key, &[plugin::fake_entry(id, &program, &[])]))
            .unwrap();
    };
    set("theirs");
    let w = backup::write(
        &paths.data,
        &tmp.0.join("elsewhere"),
        "Observatory-backup-1",
        "manual",
        &manifest::known(),
        &NoLocks,
    )
    .unwrap();
    set("mine");
    let (checked, _) = dry_run(&paths, Path::new(&w.folder)).unwrap();
    stage(&paths, &checked, &checked.manifest_sha256).unwrap();
    let notices = apply_at_start(&paths);
    assert!(notices[0].title.contains("Restored"), "{notices:?}");
    let settings = observatory_chats::SettingsStore::open(&paths.data)
        .unwrap()
        .get()
        .unwrap();
    let servers = config::servers(&settings, &key);
    let ids: Vec<&str> = servers.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["mine"]);
    assert!(servers[0].enabled, "its confirmation still counts");
    assert!(!Path::new(&w.folder).join("plugins.key").exists());
}

/// F4: the backup trusted a project; a later change from another computer ended that trust.
/// Whether or not the owner keeps the current permissions, and wherever the restore is cut off
/// or fails, the backup's trust never comes back into effect: the safety state is written
/// before the commit point, so after the commit it is already in the restored settings.
#[test]
fn an_interrupted_or_failed_restore_never_brings_back_revoked_trust() {
    use crate::permissions::mode;
    let cases = [
        (Step::SafetyState, Stop::Crash),
        (
            Step::SafetyState,
            Stop::Fail("simulated failed write".into()),
        ),
        (Step::Commit, Stop::Crash),
        (Step::Committed, Stop::Crash),
        (Step::RollbackRemoved, Stop::Crash),
    ];
    for keep in [true, false] {
        for (at, stop) in cases.iter().cloned() {
            let label = format!("keep {keep}, {stop:?} at {at:?}");
            let tmp = TempDir::new();
            let paths = fx::data_folder(&tmp.0);
            let project = tmp.0.join("app");
            fs::create_dir_all(&project).unwrap();
            let folders = [project.to_str().unwrap().to_owned()];
            let store = observatory_chats::SettingsStore::open(&paths.data).unwrap();
            store
                .update(|s| mode::grant_trust(s, "cargo", &project))
                .unwrap();
            let w = backup::write(
                &paths.data,
                &tmp.0.join("elsewhere"),
                "Observatory-backup-1",
                "manual",
                &manifest::known(),
                &NoLocks,
            )
            .unwrap();
            // A change from another computer, finished: trust in the project ends.
            store
                .update(|s| {
                    let id = mode::begin_remote_change(s, &folders);
                    mode::end_remote_change(s, id, &folders);
                })
                .unwrap();
            let generation = mode::change_generation(&store.get().unwrap());
            assert!(!mode::project_is_trusted(
                &store.get().unwrap(),
                "cargo",
                &project
            ));

            let (checked, _) = dry_run(&paths, Path::new(&w.folder)).unwrap();
            stage_with(&paths, &checked, &checked.manifest_sha256, keep).unwrap();
            // What the restored settings say at the commit point, whatever stops the run.
            let at_commit = RefCell::new(None);
            let hook = |s: &Step| {
                if *s == Step::Commit {
                    let now = store.get().unwrap();
                    *at_commit.borrow_mut() = Some((
                        mode::project_is_trusted(&now, "cargo", &project),
                        mode::change_generation(&now),
                    ));
                }
                if *s == at { Err(stop.clone()) } else { Ok(()) }
            };
            let first = apply_with(&paths, &hook);
            if let Some((trusted, seen)) = *at_commit.borrow() {
                assert!(!trusted, "{label}: trusted at the commit point");
                assert!(
                    seen >= generation,
                    "{label}: change count behind at the commit point"
                );
            } else {
                assert_eq!(
                    at,
                    Step::SafetyState,
                    "{label}: never reached the commit point"
                );
            }
            if stop == Stop::Crash {
                assert_eq!(first, vec![], "{label}");
                // Cut off after the commit point, the restored settings already hold the
                // safety state: the next start only tidies up. Before it, the next start rolls
                // back first, before any store opens.
                if matches!(at, Step::Committed | Step::RollbackRemoved) {
                    let between = store.get().unwrap();
                    assert!(
                        !mode::project_is_trusted(&between, "cargo", &project),
                        "{label}: trusted right after the commit point"
                    );
                }
                let notices = apply_at_start(&paths);
                assert!(!notices.is_empty(), "{label}");
            } else {
                assert!(
                    first[0].title.contains("could not be finished"),
                    "{label}: {first:?}"
                );
                assert!(
                    first[0].detail.contains("simulated failed write"),
                    "{label}"
                );
            }
            let settings = store.get().unwrap();
            assert!(
                !mode::project_is_trusted(&settings, "cargo", &project),
                "{label}: Auto must still ask"
            );
            assert!(
                mode::change_generation(&settings) >= generation,
                "{label}: the change count was rolled back"
            );
            assert!(!paths.restore.join("journal.json").exists(), "{label}");
        }
    }
}

/// F4: a restore that completes with "Keep current permissions" writes the kept settings and
/// the change record in the same write, before the commit point.
#[test]
fn keep_current_permissions_is_in_place_at_the_commit_point() {
    use crate::permissions::mode;
    let tmp = TempDir::new();
    let paths = fx::data_folder(&tmp.0);
    let project = tmp.0.join("app");
    fs::create_dir_all(&project).unwrap();
    let store = observatory_chats::SettingsStore::open(&paths.data).unwrap();
    store
        .update(|s| mode::grant_trust(s, "cargo", &project))
        .unwrap();
    let w = backup::write(
        &paths.data,
        &tmp.0.join("elsewhere"),
        "Observatory-backup-1",
        "manual",
        &manifest::known(),
        &NoLocks,
    )
    .unwrap();
    // Locally the trust is withdrawn (no remote change involved).
    store
        .update(|s| {
            s.set(
                mode::TRUST_KEY,
                observatory_chats::JsonValue::from(json!([])),
            )
        })
        .unwrap();
    let (checked, _) = dry_run(&paths, Path::new(&w.folder)).unwrap();
    stage_with(&paths, &checked, &checked.manifest_sha256, true).unwrap();
    let seen = RefCell::new(None);
    let hook = |s: &Step| {
        if *s == Step::Commit {
            *seen.borrow_mut() = Some(mode::project_is_trusted(
                &store.get().unwrap(),
                "cargo",
                &project,
            ));
        }
        Ok(())
    };
    let notices = apply_with(&paths, &hook);
    assert!(notices[0].title.contains("Restored"), "{notices:?}");
    assert!(notices[0].detail.contains("were kept as they were"));
    assert_eq!(*seen.borrow(), Some(false), "kept before the commit point");
    assert!(!mode::project_is_trusted(
        &store.get().unwrap(),
        "cargo",
        &project
    ));
}
