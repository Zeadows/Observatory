//! Settings › Data's safety service with an injected folder picker (no window is ever opened):
//! back up now, cancel, refused folders, check then stage a restore, and the trash commands.

use super::*;
use crate::data::picker::FixedPicker;
use crate::data::s3_fixture::{self as fx, CHAT1};
use crate::test_support::TempDir;
use std::fs;
use std::path::Path;

fn stores(paths: &AppPaths) -> Stores {
    let settings = Arc::new(SettingsStore::open(&paths.data).unwrap());
    Stores {
        memory: Arc::new(crate::memory::MemoryService::new(
            paths.memory.clone(),
            observatory_ollama::OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap(),
        )),
        knowledge: Arc::new(crate::knowledge::KnowledgeService::new(
            paths.knowledge.clone(),
            Arc::clone(&settings),
            observatory_ollama::OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap(),
            Arc::default(),
        )),
        workflows: Arc::new(crate::workflows::store::WorkflowStore::new(
            paths.workflows.clone(),
            paths.workflow_reviews.clone(),
        )),
        chats: Arc::new(ChatStore::open(&paths.data).unwrap()),
        uploads: Arc::new(UploadStore::new(&paths.data)),
        settings,
        skills: Arc::new(SkillStore::new(paths.skills.clone())),
        audit: Arc::new(SkillAudit::new(paths)),
        trash: Arc::new(Trash::new(paths.trash.clone())),
    }
}

/// The service over `paths`, with the dialog answering `answers` in turn.
fn safety(paths: &AppPaths, answers: Vec<Option<PathBuf>>) -> Safety {
    Safety::new(
        paths,
        stores(paths),
        Arc::new(FixedPicker::new(answers)),
        Arc::new(ChosenFolders::default()),
    )
}

fn service(root: &Path, answers: Vec<Option<PathBuf>>) -> (AppPaths, Safety, Arc<ChosenFolders>) {
    let paths = fx::data_folder(root);
    let chosen = Arc::new(ChosenFolders::default());
    let safety = Safety::new(
        &paths,
        stores(&paths),
        Arc::new(FixedPicker::new(answers)),
        chosen.clone(),
    );
    (paths, safety, chosen)
}

#[test]
fn back_up_now_writes_a_verified_dated_folder_where_the_owner_chose() {
    let tmp = TempDir::new();
    let target = tmp.0.join("My backups");
    fs::create_dir_all(&target).unwrap();
    let (paths, svc, chosen) = service(&tmp.0, vec![Some(target.clone()), None]);
    let r = svc.backup_now().unwrap();
    assert_eq!(r["verified"], true);
    let name = r["name"].as_str().unwrap();
    assert!(
        name.starts_with("Observatory-backup-")
            && name.len() == "Observatory-backup-20261209-143205".len(),
        "{name}"
    );
    let folder = target.join(name);
    assert!(backup::check(&folder, &backup::CheckOptions::default()).is_ok());
    fx::same(
        &fx::state(&folder.join(backup::DATA_FOLDER)),
        &fx::state(&paths.data),
    );
    // S8a: the backup reminder's time is in the settings, and in the backup too (written
    // before the copy, so the two stay the same).
    let saved = SettingsStore::open(&paths.data).unwrap().get().unwrap();
    assert!(
        saved
            .last_backup_at()
            .as_str()
            .is_some_and(|t| t.starts_with("20"))
    );
    assert!(
        fs::read_to_string(folder.join(backup::DATA_FOLDER).join("settings.json"))
            .unwrap()
            .contains("lastBackupAt")
    );
    assert!(
        chosen.all().iter().any(|p| p.ends_with("My backups")),
        "Open folder may now show it"
    );
    // The dialog cancelled: nothing happens.
    assert_eq!(svc.backup_now().unwrap(), json!({ "cancelled": true }));
    assert_eq!(fs::read_dir(&target).unwrap().count(), 1);
}

#[test]
fn a_folder_inside_the_data_folder_or_on_the_network_is_refused() {
    let tmp = TempDir::new();
    let data = tmp.0.join("data");
    let (_paths, svc, _) = service(
        &tmp.0,
        vec![
            Some(data.clone()),
            Some(data.join("chats")),
            Some(PathBuf::from(r"\\server\share\backups")),
            Some(PathBuf::from("relative")),
        ],
    );
    for _ in 0..4 {
        assert!(svc.backup_now().is_err());
    }
    assert!(fs::read_dir(&data).unwrap().flatten().all(|e| {
        !e.file_name()
            .to_string_lossy()
            .starts_with("Observatory-backup")
    }));
}

#[test]
fn a_restore_is_checked_then_staged_only_for_the_backup_that_was_checked() {
    let tmp = TempDir::new();
    let target = tmp.0.join("out");
    fs::create_dir_all(&target).unwrap();
    let (paths, first, _) = service(&tmp.0, vec![Some(target.clone())]);
    let written = first.backup_now().unwrap();
    let folder = target.join(written["name"].as_str().unwrap());

    // Staging before any check is refused.
    assert!(
        first
            .restore_stage("")
            .unwrap_err()
            .contains("Check a backup first")
    );

    let paths2 = paths.clone();
    let safety2 = safety(
        &paths,
        vec![None, Some(folder.clone()), Some(folder.clone())],
    );
    assert_eq!(
        safety2.restore_check().unwrap(),
        json!({ "cancelled": true })
    );
    fs::write(
        paths2.chats.join(format!("{CHAT1}.json")),
        fx::chat_text(CHAT1, "Edited", &[]),
    )
    .unwrap();
    let report = safety2.restore_check().unwrap();
    assert_eq!(report["chats"]["replaced"]["items"][0]["id"], CHAT1);
    assert!(
        restore::pending(&paths2).is_none(),
        "a check writes nothing"
    );

    let seen = report["manifestSha256"].as_str().unwrap().to_owned();
    assert!(
        safety2
            .restore_stage(&"0".repeat(64))
            .unwrap_err()
            .contains("not from the last check")
    );

    // The backup changed after it was checked: staging checks again and refuses.
    let settings = folder.join(backup::DATA_FOLDER).join("settings.json");
    let good = fs::read(&settings).unwrap();
    fs::write(&settings, "changed").unwrap();
    assert!(
        safety2
            .restore_stage(&seen)
            .unwrap_err()
            .contains("no longer checks out")
    );
    fs::write(&settings, &good).unwrap();

    let pending = safety2.restore_stage(&seen).unwrap();
    assert!(pending["files"].as_u64().unwrap() > 0);
    assert_eq!(
        safety2.status()["pendingRestore"]["files"],
        pending["files"]
    );
    assert!(
        safety2.restore_stage(&seen).is_err(),
        "a check is used once"
    );
    assert_eq!(safety2.restore_cancel(), Ok(true));
    assert!(safety2.status()["pendingRestore"].is_null());
    // A restore check of the data folder itself is refused.
    let safety3 = safety(&paths, vec![Some(paths.data.clone())]);
    assert!(safety3.restore_check().is_err());
}

fn set_json(s: &mut observatory_chats::Settings, key: &str, v: Value) {
    s.set(key, observatory_chats::JsonValue::from(v));
}

/// S2b review: a restore must not raise permissions without the native confirmation. The check
/// lists every permission difference; staging asks; without a yes (declined, or no dialog at
/// all) the permission settings in use just before the restore are put back after it, and
/// everything else comes from the backup.
#[test]
fn a_restore_keeps_the_current_permissions_unless_their_raise_is_confirmed() {
    use crate::permissions::confirm::{Confirmer, NoDialog, Scripted};
    use crate::permissions::engine::PermissionEngine;
    for answer in [None, Some(false), Some(true)] {
        let tmp = TempDir::new();
        let ws = TempDir::in_workspace();
        let ws_text = ws.0.display().to_string();
        let target = tmp.0.join("out");
        fs::create_dir_all(&target).unwrap();
        let (paths, first, _) = service(&tmp.0, vec![Some(target.clone())]);
        let store = SettingsStore::open(&paths.data).unwrap();
        store
            .update(|s| {
                set_json(s, "mode", json!("developer"));
                set_json(s, "allowedFolders", json!([ws_text]));
                set_json(s, "askBeforeLookup", json!(false));
                set_json(
                    s,
                    "permissionRules",
                    json!([{
                        "effect": "allow", "capability": "read", "tool": "read_file",
                        "scopeKind": "folder", "scope": ws_text, "addedAt": "2026-12-09T00:00:00Z",
                    }]),
                );
                // S8b review: "Allow an unsigned Ollama" on in the backup (with another
                // Local AI switch that is not a permission and must come back as it is).
                set_json(
                    s,
                    "localAi",
                    json!({"allowUnsigned": true, "startOnOpen": true}),
                );
            })
            .unwrap();
        let written = first.backup_now().unwrap();
        let folder = target.join(written["name"].as_str().unwrap());
        // Now narrower than the backup, and one chat changed.
        store
            .update(|s| {
                set_json(s, "mode", json!("chat"));
                set_json(s, "allowedFolders", json!([]));
                set_json(s, "askBeforeLookup", json!(true));
                set_json(s, "permissionRules", json!([]));
                set_json(s, "localAi", json!({}));
            })
            .unwrap();
        fs::write(
            paths.chats.join(format!("{CHAT1}.json")),
            fx::chat_text(CHAT1, "Edited", &[]),
        )
        .unwrap();
        let confirmer: Arc<dyn Confirmer> = match answer {
            None => Arc::new(NoDialog),
            Some(yes) => Arc::new(Scripted::new(&[yes])),
        };
        let svc = safety(&paths, vec![Some(folder.clone())])
            .with_permissions(Arc::new(PermissionEngine::new(confirmer)));
        let report = svc.restore_check().unwrap();
        let raises: Vec<String> = report["permissions"]["raises"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(raises.len(), 5, "{raises:?}");
        assert!(raises.contains(&"Allow an unsigned Ollama: off → on".to_owned()));
        assert!(raises.iter().any(|r| r.contains("Chat Only → Coding")));
        assert!(raises.iter().any(|r| r.contains(&ws_text)));
        assert!(raises.iter().any(|r| r.contains("on → off")));
        assert!(raises.iter().any(|r| r.contains("Always allow read_file")));
        assert_eq!(report["permissions"]["lowers"], json!([]));
        let pending = svc
            .restore_stage(report["manifestSha256"].as_str().unwrap())
            .unwrap();
        let kept = answer != Some(true);
        assert_eq!(
            pending["keepPermissions"] == json!(true),
            kept,
            "{answer:?}"
        );
        assert_eq!(pending.get("permissionsNote").is_some(), kept);
        let notices = restore::apply_at_start(&paths);
        assert!(
            notices
                .iter()
                .any(|n| n.title == "Restored from your backup"),
            "{answer:?}"
        );
        let now = store.get().unwrap();
        let chat = fs::read_to_string(paths.chats.join(format!("{CHAT1}.json"))).unwrap();
        assert!(!chat.contains("Edited"), "the rest comes from the backup");
        if kept {
            assert_eq!(now.mode(), "chat");
            assert!(now.allowed_folders().is_empty());
            assert!(now.ask_before_lookup());
            assert!(crate::permissions::rules::saved_rules(&now).is_empty());
            assert!(
                !now.local_ai_flag("allowUnsigned"),
                "not restored without a yes"
            );
        } else {
            assert_eq!(now.mode(), "developer");
            assert_eq!(now.allowed_folders(), vec![ws_text.as_str()]);
            assert!(!now.ask_before_lookup());
            assert_eq!(crate::permissions::rules::saved_rules(&now).len(), 1);
            assert!(now.local_ai_flag("allowUnsigned"), "confirmed: restored");
        }
        assert!(
            now.local_ai_flag("startOnOpen"),
            "the other Local AI switches come from the backup"
        );
    }
}

/// Lowering needs no dialog: a backup with narrower permissions is restored as it is, even
/// with no confirmation available.
#[test]
fn a_restore_that_only_narrows_permissions_needs_no_confirmation() {
    let tmp = TempDir::new();
    let target = tmp.0.join("out");
    fs::create_dir_all(&target).unwrap();
    let (paths, first, _) = service(&tmp.0, vec![Some(target.clone())]);
    let store = SettingsStore::open(&paths.data).unwrap();
    store
        .update(|s| set_json(s, "askBeforeLookup", json!(true)))
        .unwrap();
    let written = first.backup_now().unwrap();
    let folder = target.join(written["name"].as_str().unwrap());
    store
        .update(|s| {
            set_json(s, "askBeforeLookup", json!(false));
            set_json(s, "mode", json!("developer"));
        })
        .unwrap();
    let svc = safety(&paths, vec![Some(folder)]);
    let report = svc.restore_check().unwrap();
    assert_eq!(report["permissions"]["raises"], json!([]));
    assert_eq!(
        report["permissions"]["lowers"].as_array().unwrap().len(),
        2,
        "{report}"
    );
    let pending = svc
        .restore_stage(report["manifestSha256"].as_str().unwrap())
        .unwrap();
    assert!(pending.get("keepPermissions").is_none());
    restore::apply_at_start(&paths);
    let now = store.get().unwrap();
    assert!(now.ask_before_lookup());
    assert_eq!(now.mode(), "chat");
}

#[test]
fn the_trash_commands_return_what_the_page_shows() {
    let tmp = TempDir::new();
    let (_paths, svc, _) = service(&tmp.0, vec![]);
    svc.stores
        .trash
        .move_chat(&svc.stores.chats, &svc.stores.uploads, CHAT1)
        .unwrap();
    let list = svc.trash_list();
    assert_eq!(list["days"], 30);
    let items = list["items"].as_array().unwrap();
    assert_eq!(
        items.len(),
        2,
        "the fixture's own trashed chat and this one"
    );
    let mine = items.iter().find(|i| i["chatId"] == CHAT1).unwrap();
    assert_eq!(mine["title"], "First");
    assert_eq!(mine["uploads"], 1);
    assert_eq!(
        svc.trash_restore(mine["id"].as_str().unwrap()).unwrap(),
        json!({ "chatId": CHAT1 })
    );
    assert!(svc.trash_empty("nope").is_err());
    assert_eq!(
        svc.trash_empty(trash::EMPTY_CONFIRM).unwrap(),
        json!({ "deleted": 1 })
    );
    assert_eq!(svc.status()["emptyConfirm"], trash::EMPTY_CONFIRM);
}

/// The app's own locks, with a collection indexed again after the backup listed its files and
/// right before it is copied. While it is copied, a change to it has to wait.
struct IndexedMeanwhile<'a> {
    stores: &'a Stores,
    id: String,
}

impl IndexedMeanwhile<'_> {
    fn index(&self) {
        self.stores
            .knowledge
            .index(
                &self.id,
                None,
                crate::knowledge::index::Mode::All,
                &mut |_| {},
            )
            .unwrap();
    }
}

impl StoreLocks for IndexedMeanwhile<'_> {
    fn hold(
        &self,
        store: Store,
        rel: &str,
        copy: &mut dyn FnMut() -> io::Result<FileEntry>,
    ) -> io::Result<FileEntry> {
        if store == Store::Knowledge {
            self.index();
        }
        LiveLocks(self.stores).hold(store, rel, copy)
    }

    fn hold_collections(&self, copy: &mut dyn FnMut()) {
        use std::sync::mpsc;
        use std::time::Duration;
        self.index();
        std::thread::scope(|scope| {
            LiveLocks(self.stores).hold_collections(&mut || {
                let (tx, changed) = mpsc::channel();
                scope.spawn(move || {
                    let store = self.stores.knowledge.store();
                    let _ = tx.send(store.update(&self.id, |_| Ok(())).is_ok());
                });
                assert_eq!(
                    changed.recv_timeout(Duration::from_millis(200)),
                    Err(mpsc::RecvTimeoutError::Timeout),
                    "a collection was changed while it was copied"
                );
                copy();
            });
        });
    }
}

/// S16: a collection that is indexed again while a backup runs is copied as one: every passage
/// file its list names is in the backup.
#[test]
fn a_backup_during_indexing_has_every_passage_file_its_collections_name() {
    let tmp = TempDir::in_workspace();
    let paths = fx::data_folder(&tmp.0);
    let mine = TempDir::in_workspace();
    for n in 0..3 {
        fs::write(mine.0.join(format!("n{n}.md")), format!("Note {n}.")).unwrap();
    }
    let stores = stores(&paths);
    let knowledge = &stores.knowledge;
    knowledge.set_picker(Arc::new(FixedPicker::new([Some(mine.0.clone())])));
    let id = knowledge.create("Being indexed").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    knowledge
        .add(
            &id,
            crate::knowledge::store::SourceKind::Folder,
            &mut |_| {},
        )
        .unwrap();
    let written = backup::write(
        &paths.data,
        &tmp.0.join("backups"),
        "b",
        "manual",
        &std::collections::BTreeMap::new(),
        &IndexedMeanwhile {
            stores: &stores,
            id: id.clone(),
        },
    )
    .unwrap();
    assert_eq!(written.counts.knowledge, 2);
    let copy = Path::new(&written.folder)
        .join(backup::DATA_FOLDER)
        .join("knowledge")
        .join(&id);
    let list: serde_json::Value =
        serde_json::from_slice(&fs::read(copy.join("collection.json")).unwrap()).unwrap();
    let files = list["files"].as_array().unwrap();
    assert_eq!(files.len(), 3);
    for f in files {
        let data = f["data"].as_str().unwrap();
        assert!(copy.join(format!("{data}.json")).is_file(), "{f}");
    }
}
