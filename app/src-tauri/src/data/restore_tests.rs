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
    for at in steps {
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
