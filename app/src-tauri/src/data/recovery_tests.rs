//! M3: Undo records and search vectors are listed per folder, deleted only after a native
//! confirmation, and stay independent of the chats, the trash and backups.

use super::*;
use crate::data::trash::{EMPTY_CONFIRM, Trash};
use crate::dev::checkpoints::{Step, StepKind, hash};
use crate::permissions::confirm::{NoDialog, Scripted};
use crate::test_support::TempDir;
use observatory_chats::{ChatStore, JsonValue, UploadStore, new_message_id};
use std::fs;
use std::path::{Path, PathBuf};

const CHAT: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";
const ROOT_A: &str = "C:\\projects\\alpha";
const ROOT_B: &str = "C:\\projects\\beta";

struct Fixture {
    tmp: TempDir,
    checkpoints: Arc<CheckpointStore>,
    vectors: Arc<Cache>,
    settings: Arc<SettingsStore>,
    turns: RunningTurns,
}

/// Confirms after running `during` (something that happens while the dialog is open).
struct ConfirmAfter<F: Fn() + Send + Sync>(F);

impl<F: Fn() + Send + Sync> Confirmer for ConfirmAfter<F> {
    fn confirm(&self, _: &ConfirmPrompt) -> Confirmation {
        (self.0)();
        Confirmation::Confirmed
    }
}

impl Fixture {
    fn new() -> Self {
        let tmp = TempDir::new();
        let settings = Arc::new(SettingsStore::open(&tmp.0).unwrap());
        settings
            .update(|s| {
                s.set(
                    "allowedFolders",
                    JsonValue::Array(vec![JsonValue::from(ROOT_A)]),
                );
            })
            .unwrap();
        Self {
            checkpoints: Arc::new(CheckpointStore::new(tmp.0.join("checkpoints"))),
            vectors: Arc::new(Cache::new(tmp.0.join("workspace-embeddings"))),
            settings,
            turns: RunningTurns::default(),
            tmp,
        }
    }

    fn recovery(&self, confirmer: Arc<dyn Confirmer>) -> Recovery {
        Recovery::new(
            Arc::clone(&self.checkpoints),
            Arc::clone(&self.vectors),
            Arc::clone(&self.settings),
            confirmer,
            self.turns.clone(),
        )
    }

    /// One reply's change in `root`, with an old copy of `before`.
    fn change(&self, root: &str, before: &[u8]) -> String {
        change_in(&self.checkpoints, root, before)
    }

    fn vector_file(&self, root: &str, bytes: usize) -> PathBuf {
        let dir = self.tmp.0.join("workspace-embeddings");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(Cache::vector_file_for(root));
        fs::write(&path, vec![b' '; bytes]).unwrap();
        path
    }
}

/// One reply's change in `root`, with an old copy of `before`.
fn change_in(checkpoints: &CheckpointStore, root: &str, before: &[u8]) -> String {
    let task = new_message_id();
    checkpoints
        .begin_step(
            CHAT,
            &task,
            Step {
                step: 0,
                tool: "edit_file".into(),
                kind: StepKind::Modify,
                path: format!("{root}\\a.txt"),
                to: None,
                root: root.into(),
                dir: false,
                before_hash: Some(hash(before)),
                after_hash: Some(hash(b"new")),
                before: None,
                writing: false,
                at: String::new(),
                undone: false,
            },
            Some(before),
        )
        .unwrap();
    task
}

fn row<'a>(list: &'a Value, folder: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|r| r["folder"] == folder)
        .unwrap_or_else(|| panic!("no row for {folder}: {list}"))
}

#[test]
fn both_stores_are_listed_per_folder_and_marked_as_not_in_backups() {
    let f = Fixture::new();
    f.change(ROOT_A, b"old alpha");
    f.change(ROOT_A, b"older alpha");
    f.change(ROOT_B, b"old beta");
    f.vector_file(ROOT_A, 100);
    f.vector_file("C:\\gone", 40);
    let inv = f.recovery(Arc::new(NoDialog)).inventory();

    let c = &inv["checkpoints"];
    assert_eq!(c["replies"], 3);
    assert_eq!(c["maxReplies"], 300);
    let a = row(&c["workspaces"], ROOT_A);
    assert_eq!(
        (a["replies"].as_u64(), a["inList"].as_bool()),
        (Some(2), Some(true))
    );
    assert!(a["bytes"].as_u64().unwrap() > 0);
    // A folder no longer in the list still shows its records.
    assert_eq!(row(&c["workspaces"], ROOT_B)["inList"], false);

    let v = &inv["vectors"];
    assert_eq!(
        (v["files"].as_u64(), v["bytes"].as_u64()),
        (Some(2), Some(140))
    );
    let rows = v["workspaces"].as_array().unwrap();
    let alpha = rows.iter().find(|r| r["folder"] == ROOT_A).unwrap();
    assert_eq!(
        (alpha["bytes"].as_u64(), alpha["inList"].as_bool()),
        (Some(100), Some(true))
    );
    // A vector file whose folder isn't known any more is listed without one.
    assert!(
        rows.iter()
            .any(|r| r["folder"].is_null() && r["bytes"] == 40)
    );

    assert_eq!(inv["inBackups"], false);
    assert_eq!(inv["confirmUnavailable"], NO_DIALOG);
}

#[test]
fn undo_records_are_deleted_per_folder_only_after_a_native_confirmation() {
    let f = Fixture::new();
    let a1 = f.change(ROOT_A, b"old alpha");
    let a2 = f.change(ROOT_A, b"older alpha");
    let b = f.change(ROOT_B, b"old beta");

    // Declined: nothing is deleted.
    let declined = Arc::new(Scripted::new(&[false]));
    let err = f
        .recovery(declined.clone())
        .clean_checkpoints(ROOT_A)
        .unwrap_err();
    assert_eq!(err, "Nothing was deleted.");
    assert!(f.checkpoints.task(&a1).unwrap().is_some());
    let prompt = declined.seen.lock().unwrap()[0].clone();
    assert_eq!(prompt.title, "Delete Undo records for this folder?");
    assert!(prompt.message.contains(ROOT_A), "{}", prompt.message);
    assert!(prompt.message.contains("2 replies"), "{}", prompt.message);
    assert!(
        prompt
            .message
            .contains("Undo for those changes will no longer be available"),
        "{}",
        prompt.message
    );
    assert_eq!(prompt.confirm_label, "Delete Undo records");

    // No window: nothing is deleted either.
    let err = f
        .recovery(Arc::new(NoDialog))
        .clean_checkpoints(ROOT_A)
        .unwrap_err();
    assert_eq!(err, NO_DIALOG);
    assert!(f.checkpoints.task(&a2).unwrap().is_some());

    // Confirmed: only that folder's records go.
    let done = f
        .recovery(Arc::new(Scripted::new(&[true])))
        .clean_checkpoints(ROOT_A)
        .unwrap();
    assert_eq!(done["replies"], 2);
    assert!(done["bytes"].as_u64().unwrap() > 0);
    assert!(f.checkpoints.task(&a1).unwrap().is_none());
    assert!(f.checkpoints.task(&a2).unwrap().is_none());
    assert!(f.checkpoints.task(&b).unwrap().is_some());

    // Asking again for a folder with nothing left.
    let err = f
        .recovery(Arc::new(Scripted::new(&[true])))
        .clean_checkpoints(ROOT_A)
        .unwrap_err();
    assert!(err.contains("no Undo records"), "{err}");
}

#[test]
fn undo_records_are_not_deleted_while_a_reply_may_change_that_folder() {
    let f = Fixture::new();
    let a = f.change(ROOT_A, b"old alpha");
    let b = f.change(ROOT_B, b"old beta");
    let unknown_task = new_message_id();
    // A reply running in alpha (between tool calls, or about to delete or move a file).
    // Windows folder names ignore case.
    let alpha = if cfg!(windows) {
        "c:\\PROJECTS\\alpha"
    } else {
        ROOT_A
    };
    f.turns.start_for_test(CHAT, &[alpha]);
    let asked = Arc::new(Scripted::new(&[true]));
    let err = f
        .recovery(asked.clone())
        .clean_checkpoints(ROOT_A)
        .unwrap_err();
    assert_eq!(err, REPLY_RUNNING);
    assert!(asked.seen.lock().unwrap().is_empty(), "no dialog");
    assert!(f.checkpoints.task(&a).unwrap().is_some());
    // Another folder is not held up.
    let done = f
        .recovery(Arc::new(Scripted::new(&[true])))
        .clean_checkpoints(ROOT_B)
        .unwrap();
    assert_eq!(done["replies"], 1);
    assert!(f.checkpoints.task(&b).unwrap().is_none());
    // Records with no known folder could be that reply's: refused too.
    fs::create_dir_all(f.checkpoints.root().join(&unknown_task)).unwrap();
    let err = f
        .recovery(Arc::new(Scripted::new(&[true])))
        .clean_checkpoints("")
        .unwrap_err();
    assert_eq!(err, REPLY_RUNNING);
    assert!(f.checkpoints.root().join(&unknown_task).is_dir());
    // Finished: the cleanup goes ahead.
    f.turns.stop_for_test(CHAT);
    let done = f
        .recovery(Arc::new(Scripted::new(&[true])))
        .clean_checkpoints(ROOT_A)
        .unwrap();
    assert_eq!(done["replies"], 1);
}

#[test]
fn a_reply_started_while_the_dialog_is_open_stops_the_cleanup() {
    let f = Fixture::new();
    let a = f.change(ROOT_A, b"old alpha");
    let turns = f.turns.clone();
    let err = f
        .recovery(Arc::new(ConfirmAfter(move || {
            turns.start_for_test(CHAT, &[ROOT_A]);
        })))
        .clean_checkpoints(ROOT_A)
        .unwrap_err();
    assert_eq!(err, REPLY_RUNNING);
    assert!(f.checkpoints.task(&a).unwrap().is_some());
}

#[test]
fn a_record_made_while_the_dialog_is_open_is_kept() {
    let f = Fixture::new();
    let counted = f.change(ROOT_A, b"old alpha");
    let made = Arc::new(std::sync::Mutex::new(String::new()));
    let (store, during) = (Arc::clone(&f.checkpoints), Arc::clone(&made));
    let done = f
        .recovery(Arc::new(ConfirmAfter(move || {
            *during.lock().unwrap() = change_in(&store, ROOT_A, b"newer alpha");
        })))
        .clean_checkpoints(ROOT_A)
        .unwrap();
    assert_eq!(done["replies"], 1, "only the record the dialog counted");
    assert!(f.checkpoints.task(&counted).unwrap().is_none());
    let made = made.lock().unwrap().clone();
    assert!(!made.is_empty());
    assert!(f.checkpoints.task(&made).unwrap().is_some());
}

fn begin_writing(checkpoints: &CheckpointStore, root: &str) -> String {
    let task = new_message_id();
    checkpoints
        .begin_write(
            CHAT,
            &task,
            Step {
                step: 0,
                tool: "write_file".into(),
                kind: StepKind::Modify,
                path: format!("{root}\\b.txt"),
                to: None,
                root: root.into(),
                dir: false,
                before_hash: Some(hash(b"before")),
                after_hash: Some(hash(b"after")),
                before: None,
                writing: false,
                at: String::new(),
                undone: false,
            },
            Some(b"before"),
            b"after",
        )
        .unwrap();
    task
}

#[test]
fn a_record_still_being_written_is_kept_and_an_interrupted_one_can_be_removed() {
    let f = Fixture::new();
    let done = f.change(ROOT_A, b"old");
    let task = begin_writing(&f.checkpoints, ROOT_A);
    // Its reply is still running (here between writes, changing no folder right now).
    f.turns.start_for_test(CHAT, &[]);
    let result = f
        .recovery(Arc::new(Scripted::new(&[true])))
        .clean_checkpoints(ROOT_A)
        .unwrap();
    assert_eq!(
        (result["replies"].as_u64(), result["keptWriting"].as_u64()),
        (Some(1), Some(1))
    );
    assert!(f.checkpoints.task(&done).unwrap().is_none());
    assert!(f.checkpoints.task(&task).unwrap().is_some());
    // The reply ended without finishing the write: listed as interrupted, never stuck.
    f.turns.stop_for_test(CHAT);
    let inv = f.recovery(Arc::new(NoDialog)).inventory();
    let a = row(&inv["checkpoints"]["workspaces"], ROOT_A);
    assert_eq!(
        (a["interrupted"].as_u64(), a["writing"].as_u64()),
        (Some(1), Some(0))
    );
    // Declined: kept, and the dialog says what removing it means.
    let asked = Arc::new(Scripted::new(&[false]));
    f.recovery(asked.clone())
        .clean_checkpoints(ROOT_A)
        .unwrap_err();
    let prompt = asked.seen.lock().unwrap()[0].clone();
    assert!(
        prompt
            .message
            .contains("1 reply stopped while saving a file"),
        "{}",
        prompt.message
    );
    assert!(f.checkpoints.task(&task).unwrap().is_some());
    let result = f
        .recovery(Arc::new(Scripted::new(&[true])))
        .clean_checkpoints(ROOT_A)
        .unwrap();
    assert_eq!(
        (result["replies"].as_u64(), result["keptWriting"].as_u64()),
        (Some(1), Some(0))
    );
    assert!(f.checkpoints.task(&task).unwrap().is_none());
}

/// Review §4: a Chat Only or read-only reply changes no files, so it doesn't hold up cleanup.
#[test]
fn a_reply_that_cannot_change_files_does_not_block_cleanup() {
    let f = Fixture::new();
    let a = f.change(ROOT_A, b"old alpha");
    f.turns.start_for_test(CHAT, &[]);
    let done = f
        .recovery(Arc::new(Scripted::new(&[true])))
        .clean_checkpoints(ROOT_A)
        .unwrap();
    assert_eq!(done["replies"], 1);
    assert!(f.checkpoints.task(&a).unwrap().is_none());
}

/// One reply that changed files in both `first` and `second`.
fn change_in_two(checkpoints: &CheckpointStore, first: &str, second: &str) -> String {
    let task = change_in(checkpoints, first, b"old first");
    let s = Step {
        step: 0,
        tool: "edit_file".into(),
        kind: StepKind::Modify,
        path: format!("{second}\\b.txt"),
        to: None,
        root: second.into(),
        dir: false,
        before_hash: Some(hash(b"old second")),
        after_hash: Some(hash(b"new")),
        before: None,
        writing: false,
        at: String::new(),
        undone: false,
    };
    checkpoints
        .begin_step(CHAT, &task, s, Some(b"old second"))
        .unwrap();
    task
}

/// Review M6: a reply that changed two folders is listed under both, counted once, and
/// deleting it from either names the other folder and what it loses.
#[test]
fn a_reply_that_changed_two_folders_is_listed_under_both_and_its_deletion_names_both() {
    let f = Fixture::new();
    let both = change_in_two(&f.checkpoints, ROOT_A, ROOT_B);
    let only_b = f.change(ROOT_B, b"old beta");
    let inv = f.recovery(Arc::new(NoDialog)).inventory();
    let c = &inv["checkpoints"];
    assert_eq!(c["replies"], 2, "counted once in the total");
    let a = row(&c["workspaces"], ROOT_A);
    let b = row(&c["workspaces"], ROOT_B);
    assert_eq!(
        (a["replies"].as_u64(), a["shared"].as_u64()),
        (Some(1), Some(1))
    );
    assert_eq!(
        (b["replies"].as_u64(), b["shared"].as_u64()),
        (Some(2), Some(1))
    );
    let total = c["bytes"].as_u64().unwrap();
    assert!(a["bytes"].as_u64().unwrap() + b["bytes"].as_u64().unwrap() > total);

    // Cleaning B names A too.
    let asked = Arc::new(Scripted::new(&[false]));
    f.recovery(asked.clone())
        .clean_checkpoints(ROOT_B)
        .unwrap_err();
    let prompt = asked.seen.lock().unwrap()[0].clone();
    assert_eq!(prompt.title, "Delete Undo records for these folders?");
    assert!(prompt.message.contains(ROOT_B), "{}", prompt.message);
    assert!(
        prompt.message.contains(&format!(
            "Of these, 1 reply also changed files in:\n{ROOT_A}"
        )),
        "{}",
        prompt.message
    );
    assert!(
        prompt
            .message
            .contains("Undo for its changes in those folders will no longer be available"),
        "{}",
        prompt.message
    );
    // A reply running in A (the other folder) blocks it too.
    f.turns
        .start_for_test("bbbbbbbbbbbbbbbbbbbbbbbb", &[ROOT_A]);
    let err = f
        .recovery(Arc::new(Scripted::new(&[true])))
        .clean_checkpoints(ROOT_B)
        .unwrap_err();
    assert_eq!(err, REPLY_RUNNING);
    f.turns.stop_for_test("bbbbbbbbbbbbbbbbbbbbbbbb");
    let done = f
        .recovery(Arc::new(Scripted::new(&[true])))
        .clean_checkpoints(ROOT_B)
        .unwrap();
    assert_eq!(done["replies"], 2);
    assert_eq!(done["otherFolders"], json!([ROOT_A]));
    assert!(f.checkpoints.task(&both).unwrap().is_none());
    assert!(f.checkpoints.task(&only_b).unwrap().is_none());
    // Nothing is left under A either.
    let inv = f.recovery(Arc::new(NoDialog)).inventory();
    assert_eq!(inv["checkpoints"]["replies"], 0);
}

/// Review 2026-12-17: a record kept because it is still being written never puts its other
/// folders in the dialog ("0 replies also changed files in: B").
#[test]
fn a_record_kept_while_writing_adds_no_other_folders_to_the_dialog() {
    let f = Fixture::new();
    let done = f.change(ROOT_A, b"old");
    let writing = begin_writing(&f.checkpoints, ROOT_A);
    let s = Step {
        step: 0,
        tool: "edit_file".into(),
        kind: StepKind::Modify,
        path: format!("{ROOT_B}/b.txt"),
        to: None,
        root: ROOT_B.into(),
        dir: false,
        before_hash: Some(hash(b"old second")),
        after_hash: Some(hash(b"new")),
        before: None,
        writing: false,
        at: String::new(),
        undone: false,
    };
    f.checkpoints
        .begin_step(CHAT, &writing, s, Some(b"old second"))
        .unwrap();
    // Its reply is still running, between writes.
    f.turns.start_for_test(CHAT, &[]);
    let asked = Arc::new(Scripted::new(&[true]));
    let result = f.recovery(asked.clone()).clean_checkpoints(ROOT_A).unwrap();
    let prompt = asked.seen.lock().unwrap()[0].clone();
    assert_eq!(prompt.title, "Delete Undo records for this folder?");
    assert!(
        !prompt.message.contains("also changed files in"),
        "{}",
        prompt.message
    );
    assert!(!prompt.message.contains(ROOT_B), "{}", prompt.message);
    assert_eq!(result["otherFolders"], json!([]));
    assert_eq!(
        (result["replies"].as_u64(), result["keptWriting"].as_u64()),
        (Some(1), Some(1))
    );
    assert!(f.checkpoints.task(&done).unwrap().is_none());
    assert!(f.checkpoints.task(&writing).unwrap().is_some());
}

/// Review M6: a record that gained a folder while the dialog was open is kept.
#[test]
fn a_record_that_reached_another_folder_during_the_dialog_is_kept() {
    let f = Fixture::new();
    let task = f.change(ROOT_A, b"old alpha");
    let store = Arc::clone(&f.checkpoints);
    let t = task.clone();
    let done = f
        .recovery(Arc::new(ConfirmAfter(move || {
            let s = Step {
                step: 0,
                tool: "edit_file".into(),
                kind: StepKind::Create,
                path: format!("{ROOT_B}\\c.txt"),
                to: None,
                root: ROOT_B.into(),
                dir: false,
                before_hash: None,
                after_hash: Some(hash(b"new")),
                before: None,
                writing: false,
                at: String::new(),
                undone: false,
            };
            store.begin_step(CHAT, &t, s, None).unwrap();
        })))
        .clean_checkpoints(ROOT_A)
        .unwrap();
    assert_eq!(
        (done["replies"].as_u64(), done["changed"].as_u64()),
        (Some(0), Some(1))
    );
    assert!(f.checkpoints.task(&task).unwrap().is_some());
}

/// Final review F11: a record replaced under the same name while the dialog is open (same
/// folder, different content) is kept: the confirmation covered other bytes.
#[test]
fn a_record_replaced_under_the_same_name_during_the_dialog_is_kept() {
    let f = Fixture::new();
    let task = f.change(ROOT_A, b"old alpha");
    let file = f.checkpoints.root().join(&task).join("task.json");
    let snapshot = f.checkpoints.root().join(&task).join("1.before");
    let (rec, snap) = (file.clone(), snapshot.clone());
    let done = f
        .recovery(Arc::new(ConfirmAfter(move || {
            // Same id and roots; another chat and another saved copy.
            let text = fs::read_to_string(&rec)
                .unwrap()
                .replace(CHAT, "bbbbbbbbbbbbbbbbbbbbbbbb");
            fs::write(&rec, text).unwrap();
            fs::write(&snap, b"a different saved copy").unwrap();
        })))
        .clean_checkpoints(ROOT_A)
        .unwrap();
    assert_eq!(
        (done["replies"].as_u64(), done["changed"].as_u64()),
        (Some(0), Some(1))
    );
    assert!(file.exists() && snapshot.exists());
}

/// Final review F11: search vectors saved again while the dialog is open are kept.
#[test]
fn search_vectors_saved_again_during_the_dialog_are_kept() {
    let f = Fixture::new();
    let path = f.vector_file(ROOT_A, 100);
    let p = path.clone();
    let err = f
        .recovery(Arc::new(ConfirmAfter(move || {
            fs::write(&p, vec![b'x'; 140]).unwrap();
        })))
        .clean_vectors(&Cache::vector_file_for(ROOT_A))
        .unwrap_err();
    assert!(err.contains("saved again while you were deciding"), "{err}");
    assert_eq!(fs::read(&path).unwrap().len(), 140);
}

/// Review H10: when the store itself leads somewhere else, Settings lists and deletes nothing
/// there. Review 2026-12-17: a linked store never blocks normal work, so a change is still
/// saved through it, and pruning there removes only the store's own file names.
#[test]
fn a_linked_checkpoints_folder_keeps_undo_working_but_is_never_cleaned_up() {
    let f = Fixture::new();
    let elsewhere = f.tmp.0.join("elsewhere");
    let victim = elsewhere.join("0123456789abcdef");
    fs::create_dir_all(&victim).unwrap();
    fs::write(victim.join("keep.txt"), b"unrelated").unwrap();
    fs::write(victim.join("1.before"), b"old copy").unwrap();
    if !crate::test_support::junction_or_skip(
        f.checkpoints.root(),
        &elsewhere,
        "a linked Undo records folder",
    ) {
        return;
    }
    let inv = f.recovery(Arc::new(NoDialog)).inventory();
    let c = &inv["checkpoints"];
    assert_eq!(c["unreadable"], true);
    assert!(c["replies"].is_null() && c["bytes"].is_null(), "{c}");
    let problem = c["problem"].as_str().unwrap();
    assert!(problem.contains("is a link"), "{c}");
    assert!(problem.contains("Undo still works"), "{c}");
    let asked = Arc::new(Scripted::new(&[true]));
    let err = f.recovery(asked.clone()).clean_checkpoints("").unwrap_err();
    assert!(err.contains("won’t list or delete anything"), "{err}");
    assert!(asked.seen.lock().unwrap().is_empty(), "no dialog");
    assert!(victim.join("keep.txt").exists() && victim.join("1.before").exists());
    // A new change is saved through it, so the edit goes ahead with Undo.
    let s = Step {
        step: 0,
        tool: "edit_file".into(),
        kind: StepKind::Create,
        path: format!("{ROOT_A}\\a.txt"),
        to: None,
        root: ROOT_A.into(),
        dir: false,
        before_hash: None,
        after_hash: Some(hash(b"new")),
        before: None,
        writing: false,
        at: String::new(),
        undone: false,
    };
    let task = new_message_id();
    f.checkpoints
        .begin_step(CHAT, &task, s.clone(), None)
        .unwrap();
    assert!(f.checkpoints.task(&task).unwrap().is_some());
    assert!(elsewhere.join(&task).join("task.json").exists());
    assert!(victim.join("keep.txt").exists());
    // Final review F6: the linked store holds a folder with no record, so ownership can't be
    // proved there: pruning (room for two replies) deletes nothing and the change is refused
    // with a plain "out of room for Undo" message.
    let small =
        crate::dev::checkpoints::CheckpointStore::new(f.checkpoints.root()).with_limits(1 << 20, 2);
    let err = small
        .begin_step(CHAT, &new_message_id(), s.clone(), None)
        .unwrap_err();
    assert!(err.contains("Undo records are full"), "{err}");
    assert!(err.contains("can’t confirm it wrote"), "{err}");
    assert!(
        victim.join("1.before").exists(),
        "an unproved file is never pruned"
    );
    assert!(victim.join("keep.txt").exists());
    assert!(
        f.checkpoints.task(&task).unwrap().is_some(),
        "no real task went either"
    );
    // Once every entry there is the store's own, pruning through the link works as usual.
    fs::remove_dir_all(&victim).unwrap();
    let older = new_message_id();
    small.begin_step(CHAT, &older, s.clone(), None).unwrap();
    small.begin_step(CHAT, &new_message_id(), s, None).unwrap();
    assert!(
        f.checkpoints.task(&task).unwrap().is_none(),
        "the oldest was pruned"
    );
    assert!(f.checkpoints.task(&older).unwrap().is_some());
    // Start-up still warns about it.
    let paths = crate::paths::AppPaths::under(&f.tmp.0);
    let warnings = crate::lifecycle::startup::check_folders(&paths).unwrap();
    assert!(
        warnings.iter().any(|w| w.title.contains("Undo records")),
        "{warnings:?}"
    );
}

/// Review H10: a link inside the store, with a task's name, is never entered or deleted, and a
/// folder without a record loses only files this store writes.
#[test]
fn links_and_unknown_files_inside_the_store_are_left_alone() {
    let f = Fixture::new();
    let kept = f.change(ROOT_A, b"old");
    let outside = f.tmp.0.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("keep.txt"), b"unrelated").unwrap();
    let linked = f.checkpoints.root().join("fedcba9876543210");
    let made = crate::test_support::junction_or_skip(&linked, &outside, "a linked task folder");
    // A task-named folder with no record, holding a store file and a file the store never writes.
    let stray = f.checkpoints.root().join("00000000000000aa");
    fs::create_dir_all(&stray).unwrap();
    fs::write(stray.join("1.before"), b"old").unwrap();
    fs::write(stray.join("notes.txt"), b"not ours").unwrap();
    let inv = f.recovery(Arc::new(NoDialog)).inventory();
    let c = &inv["checkpoints"];
    assert_eq!(c["unreadable"], false);
    if made {
        assert!(
            c["problem"]
                .as_str()
                .unwrap()
                .contains("Links are never followed"),
            "{c}"
        );
    }
    let unknown = row(&c["workspaces"], "");
    assert_eq!(unknown["replies"], 1, "the stray folder, not the link");
    let done = f
        .recovery(Arc::new(Scripted::new(&[true])))
        .clean_checkpoints("")
        .unwrap();
    // F11: some files went and one was left, so it is reported as partial, not as a failure.
    assert_eq!(
        (
            done["replies"].as_u64(),
            done["partial"].as_u64(),
            done["failed"].as_u64()
        ),
        (Some(0), Some(1), Some(0))
    );
    assert!(!stray.join("1.before").exists());
    assert!(
        stray.join("notes.txt").exists(),
        "never deleted recursively"
    );
    assert!(outside.join("keep.txt").exists());
    if made {
        assert!(linked.exists());
    }
    assert!(f.checkpoints.task(&kept).unwrap().is_some());
}

/// H10: an oversized record is never parsed (its folder is listed without a known folder).
#[test]
fn an_oversized_record_is_not_read() {
    let f = Fixture::new();
    let task = f.change(ROOT_A, b"old");
    let file = f.checkpoints.root().join(&task).join("task.json");
    let mut big = fs::read(&file).unwrap();
    big.resize(
        crate::dev::checkpoints::MAX_RECORD_BYTES as usize + 10,
        b' ',
    );
    fs::write(&file, big).unwrap();
    assert!(f.checkpoints.task(&task).unwrap_err().contains("too large"));
    let inv = f.recovery(Arc::new(NoDialog)).inventory();
    assert_eq!(row(&inv["checkpoints"]["workspaces"], "")["replies"], 1);
}

/// Review §3: a store that can't be read says so, with no sizes, instead of "nothing saved".
#[test]
fn unreadable_stores_are_reported_not_shown_as_empty() {
    let f = Fixture::new();
    fs::write(f.checkpoints.root(), b"a file where the folder should be").unwrap();
    let vectors = f.tmp.0.join("workspace-embeddings");
    fs::write(&vectors, b"a file too").unwrap();
    let inv = f.recovery(Arc::new(NoDialog)).inventory();
    for store in ["checkpoints", "vectors"] {
        let s = &inv[store];
        assert_eq!(s["unreadable"], true, "{store}: {s}");
        assert!(s["bytes"].is_null(), "{store}: {s}");
        assert!(s["problem"].is_string(), "{store}: {s}");
    }
    let err = f
        .recovery(Arc::new(Scripted::new(&[true])))
        .clean_vectors(&Cache::vector_file_for(ROOT_A))
        .unwrap_err();
    assert!(err.contains("search vectors folder"), "{err}");
}

#[test]
fn a_linked_vectors_folder_is_refused() {
    let f = Fixture::new();
    let elsewhere = f.tmp.0.join("elsewhere-vectors");
    fs::create_dir_all(&elsewhere).unwrap();
    let id = Cache::vector_file_for(ROOT_A);
    fs::write(elsewhere.join(&id), b"[]").unwrap();
    if !crate::test_support::junction_or_skip(
        &f.tmp.0.join("workspace-embeddings"),
        &elsewhere,
        "a linked search vectors folder",
    ) {
        return;
    }
    let inv = f.recovery(Arc::new(NoDialog)).inventory();
    assert_eq!(inv["vectors"]["unreadable"], true);
    assert!(f.vectors.remove_vector_file(&id, None).is_err());
    assert!(elsewhere.join(&id).exists());
}

#[test]
fn search_vectors_are_deleted_one_folder_at_a_time_after_confirmation() {
    let f = Fixture::new();
    let alpha = f.vector_file(ROOT_A, 100);
    let other = f.vector_file(ROOT_B, 50);
    let id = Cache::vector_file_for(ROOT_A);

    let err = f
        .recovery(Arc::new(NoDialog))
        .clean_vectors(&id)
        .unwrap_err();
    assert_eq!(err, NO_DIALOG);
    assert!(alpha.exists());

    let seen = Arc::new(Scripted::new(&[true]));
    let done = f.recovery(seen.clone()).clean_vectors(&id).unwrap();
    assert_eq!(
        (done["bytes"].as_u64(), done["removed"].as_bool()),
        (Some(100), Some(true))
    );
    assert!(!alpha.exists());
    assert!(other.exists());
    let prompt = seen.seen.lock().unwrap()[0].clone();
    assert!(prompt.message.contains(ROOT_A), "{}", prompt.message);
    assert!(
        prompt.message.contains("Undo is not affected"),
        "{}",
        prompt.message
    );
    assert!(
        prompt
            .message
            .contains("a search already running in this folder may save them again"),
        "{}",
        prompt.message
    );
    // An empty vector file removed is removed, not "already gone".
    let empty = f.vector_file(ROOT_B, 0);
    let done = f
        .recovery(Arc::new(Scripted::new(&[true])))
        .clean_vectors(&Cache::vector_file_for(ROOT_B))
        .unwrap();
    assert_eq!(
        (done["bytes"].as_u64(), done["removed"].as_bool()),
        (Some(0), Some(true))
    );
    assert!(!empty.exists());

    // Only vector file names are accepted.
    for bad in ["..\\settings.json", "settings.json", "", &id.to_uppercase()] {
        let err = f
            .recovery(Arc::new(Scripted::new(&[true])))
            .clean_vectors(bad)
            .unwrap_err();
        assert!(err.contains("isn't a search vector file"), "{bad}: {err}");
    }
}

fn files_under(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                stack.push(e.path());
            } else {
                out.push(e.path().strip_prefix(dir).unwrap().display().to_string());
            }
        }
    }
    out.sort();
    out
}

#[test]
fn the_trash_and_the_cleanup_never_touch_each_other() {
    let f = Fixture::new();
    let task = f.change(ROOT_A, b"old alpha");
    f.vector_file(ROOT_A, 10);
    let chats = ChatStore::open(&f.tmp.0).unwrap();
    let uploads = UploadStore::new(&f.tmp.0);
    let trash = Trash::new(f.tmp.0.join("trash"));
    let first = chats.create("qwen3:8b").unwrap();
    let second = chats.create("qwen3:8b").unwrap();

    // Deleting a chat and emptying the trash keep the Undo records and vectors.
    let before = files_under(&f.tmp.0.join("checkpoints"));
    assert!(trash.move_chat(&chats, &uploads, first.id()).unwrap());
    assert_eq!(trash.empty(EMPTY_CONFIRM).unwrap(), 1);
    assert_eq!(files_under(&f.tmp.0.join("checkpoints")), before);
    assert!(f.checkpoints.task(&task).unwrap().is_some());
    assert_eq!(f.vectors.vector_files().len(), 1);

    // Cleaning up keeps the chats and the trash.
    assert!(trash.move_chat(&chats, &uploads, second.id()).unwrap());
    let in_trash = files_under(&f.tmp.0.join("trash"));
    let recovery = f.recovery(Arc::new(Scripted::new(&[true, true])));
    recovery.clean_checkpoints(ROOT_A).unwrap();
    recovery
        .clean_vectors(&Cache::vector_file_for(ROOT_A))
        .unwrap();
    assert_eq!(files_under(&f.tmp.0.join("trash")), in_trash);
    assert_eq!(trash.list().len(), 1);
    assert!(f.checkpoints.task(&task).unwrap().is_none());
}

#[test]
fn sizes_read_plainly_in_the_dialog() {
    assert_eq!(size_text(300), "300 bytes");
    assert_eq!(size_text(2048), "2 KB");
    assert_eq!(size_text(5 * 1024 * 1024 + 300_000), "5.3 MB");
}
