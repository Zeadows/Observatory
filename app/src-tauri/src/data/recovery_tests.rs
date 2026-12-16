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

#[test]
fn a_record_still_being_written_is_kept() {
    let f = Fixture::new();
    let done = f.change(ROOT_A, b"old");
    let task = new_message_id();
    f.checkpoints
        .begin_write(
            CHAT,
            &task,
            Step {
                step: 0,
                tool: "write_file".into(),
                kind: StepKind::Modify,
                path: format!("{ROOT_A}\\b.txt"),
                to: None,
                root: ROOT_A.into(),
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
    assert_eq!(done["bytes"], 100);
    assert!(!alpha.exists());
    assert!(other.exists());
    let prompt = seen.seen.lock().unwrap()[0].clone();
    assert!(prompt.message.contains(ROOT_A), "{}", prompt.message);
    assert!(
        prompt.message.contains("Undo is not affected"),
        "{}",
        prompt.message
    );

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
