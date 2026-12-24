//! S15: files, Undo and permission state across the branches of a chat, through the real turn
//! loop. The fake model makes the calls written in the question (after `CALLS`), then answers.

use super::*;
use crate::permissions::mode::Mode;
use crate::permissions::model::EditApproval;
use std::path::Path;

const MODEL: &str = "qwen3:8b";

/// Makes the calls that the last question lists, one request each.
fn scripted_model() -> FakeOllama {
    tool_model(|body, s| {
        let messages = body["messages"].as_array().unwrap();
        // Not the workspace context, which follows the question as a message of its own.
        let has_calls = |m: &Value| m["content"].as_str().is_some_and(|c| c.contains("CALLS"));
        let asked = messages.iter().rposition(has_calls).expect("a question");
        let done = messages[asked..]
            .iter()
            .filter(|m| m["role"] == "tool")
            .count();
        let text = messages[asked]["content"].as_str().unwrap();
        let calls: Vec<(String, Value)> = text
            .split_once("CALLS")
            .and_then(|(_, json)| {
                serde_json::Deserializer::from_str(json)
                    .into_iter()
                    .next()?
                    .ok()
            })
            .unwrap_or_default();
        match calls.get(done).filter(|_| body.get("tools").is_some()) {
            Some((name, args)) => stream_lines(
                s,
                &[
                    json!({"message": {"role": "assistant", "content": "",
                        "thinking": format!("Step {done}. ")}}),
                    json!({"message": {"role": "assistant", "content": format!("Doing {done}. ")}}),
                    tool_call_line(name, args.clone()),
                ],
            ),
            None => stream_lines(
                s,
                &[json!({"message": {"role": "assistant", "content": "Done."}})],
            ),
        }
    })
}

fn question(calls: Value) -> String {
    format!("Please do this. CALLS{calls}")
}

fn edit_call(path: &str, old: &str, new: &str) -> Value {
    json!(["edit_file", {"path": path, "old_text": old, "new_text": new}])
}

struct World {
    p: Project,
    svc: Arc<ChatService>,
    _fake: FakeOllama,
    data: TempDir,
}

impl World {
    /// Edits in the workspace folder are applied without asking.
    fn new() -> Self {
        let p = project();
        let fake = scripted_model();
        let data = TempDir::new();
        let svc = service_with(&fake, &data, Arc::new(Scripted::new(&[])));
        existing_developer(&svc, &[p.dir.as_str()], false);
        svc.settings_store()
            .update(|s| s.set("editApproval", EditApproval::AllowInFolder.id()))
            .unwrap();
        Self {
            p,
            svc,
            _fake: fake,
            data,
        }
    }

    fn channel() -> (crate::chat::service::Sink, Receiver<Value>) {
        let (tx, rx) = mpsc::channel();
        (
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
            rx,
        )
    }

    /// Sends a question; returns the chat, the question's id and the saved reply.
    fn send(&self, chat: Option<&str>, calls: Value) -> (String, String, Value) {
        let (sink, rx) = Self::channel();
        let start = self.svc.send(chat, &question(calls), MODEL, sink).unwrap();
        let reply = until_saved(&rx).pop().unwrap()["message"].clone();
        (
            start["chat"]["id"].as_str().unwrap().to_owned(),
            start["userMessage"]["id"].as_str().unwrap().to_owned(),
            reply,
        )
    }

    /// Edits a question; returns the start event and the saved reply.
    fn edit(&self, chat: &str, message: &str, calls: Value) -> (Value, Value) {
        let (sink, rx) = Self::channel();
        let start = self
            .svc
            .edit(chat, message, &question(calls), MODEL, sink)
            .unwrap();
        (start, until_saved(&rx).pop().unwrap()["message"].clone())
    }

    fn try_again(&self, chat: &str, reply: Option<&str>) -> Result<(Value, Value), String> {
        let (sink, rx) = Self::channel();
        let start = self
            .svc
            .try_again(chat, reply, MODEL, &Default::default(), sink)?;
        Ok((start, until_saved(&rx).pop().unwrap()["message"].clone()))
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(Path::new(&self.p.dir).join(path)).unwrap()
    }

    fn exists(&self, path: &str) -> bool {
        Path::new(&self.p.dir).join(path).exists()
    }
}

fn id(v: &Value) -> &str {
    v["id"].as_str().unwrap()
}

#[test]
fn switching_never_changes_a_file_and_the_hidden_changes_can_be_undone() {
    let w = World::new();
    let (chat, q, first) = w.send(None, json!([edit_call("README.md", "4217", "1111")]));
    // One branch: nothing comes from another one.
    let none = w.svc.branch_files(&chat).unwrap();
    assert_eq!(
        none,
        json!({ "replies": [], "more": 0, "commands": 0, "pluginCalls": 0, "commandReplies": [] })
    );
    // The edited question changes another file. Both changes are on disk.
    let (_, second) = w.edit(&chat, &q, json!([edit_call("src/a.txt", "alpha", "omega")]));
    assert!(w.read("README.md").contains("1111"));
    assert_eq!(w.read("src/a.txt"), "omega\n");
    let files = w.svc.branch_files(&chat).unwrap();
    assert_eq!(files["replies"][0]["messageId"], first["id"]);
    assert_eq!(files["replies"][0]["canUndo"], true, "{files}");
    assert!(
        files["replies"][0]["files"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("README.md")
    );
    assert!(
        files["replies"][0]["question"]
            .as_str()
            .unwrap()
            .starts_with("Please do this.")
    );
    // Switching back and forth leaves the files alone; the other branch's change is named.
    w.svc.show_branch(&chat, id(&first)).unwrap();
    assert!(w.read("README.md").contains("1111"));
    assert_eq!(w.read("src/a.txt"), "omega\n");
    let files = w.svc.branch_files(&chat).unwrap();
    assert_eq!(files["replies"].as_array().unwrap().len(), 1);
    assert_eq!(files["replies"][0]["messageId"], second["id"]);
    // Undo by the hidden reply: its file only, and it is marked where it is stored.
    let undone = w.svc.undo_changes(&chat, id(&second), None).unwrap();
    assert_eq!(undone["undone"], json!([1]));
    assert_eq!(w.read("src/a.txt"), "alpha\n");
    assert!(w.read("README.md").contains("1111"));
    assert_eq!(
        w.svc.branch_files(&chat).unwrap()["replies"],
        json!([]),
        "nothing of another branch is left on disk"
    );
    let shown = w.svc.show_branch(&chat, id(&second)).unwrap();
    assert_eq!(
        shown["chat"]["messages"][1]["lookups"][0]["change"]["undone"],
        true
    );
    let rows = w.svc.branches(&chat, false).unwrap();
    let changes: Vec<u64> = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["changes"].as_u64().unwrap())
        .collect();
    assert_eq!(changes, [1, 0], "{rows}");
}

/// The file reads exactly as the first branch left it, so only the branch rule can refuse.
#[test]
fn undo_is_refused_where_a_later_branch_built_on_the_same_file() {
    let w = World::new();
    let (chat, q, first) = w.send(None, json!([edit_call("README.md", "4217", "1111")]));
    let (_, second) = w.edit(
        &chat,
        &q,
        json!([
            edit_call("README.md", "1111", "2222"),
            edit_call("README.md", "2222", "1111")
        ]),
    );
    let files = w.svc.branch_files(&chat).unwrap();
    assert_eq!(files["replies"][0]["canUndo"], false);
    let reason = files["replies"][0]["reason"].as_str().unwrap();
    assert!(reason.contains("another version"), "{reason}");
    for step in [None, Some(1)] {
        let refused = w.svc.undo_changes(&chat, id(&first), step).unwrap();
        assert_eq!(refused["undone"], json!([]));
        assert_eq!(refused["refused"][0]["reason"], json!(reason));
    }
    assert!(w.read("README.md").contains("1111"));
    // The same holds from the other side: which branch is shown makes no difference.
    w.svc.show_branch(&chat, id(&first)).unwrap();
    let refused = w.svc.undo_changes(&chat, id(&first), None).unwrap();
    assert_eq!(refused["refused"][0]["reason"], json!(reason));
    // The later branch first, then the earlier one.
    let undone = w.svc.undo_changes(&chat, id(&second), None).unwrap();
    assert_eq!(undone["undone"], json!([2, 1]));
    let undone = w.svc.undo_changes(&chat, id(&first), None).unwrap();
    assert_eq!(undone["undone"], json!([1]));
    assert!(w.read("README.md").contains("4217"));
}

#[test]
fn moving_a_folder_back_is_refused_when_another_branch_changed_a_file_in_it() {
    let w = World::new();
    let (chat, q, first) = w.send(None, json!([["move", {"from": "src", "to": "lib"}]]));
    assert!(w.exists("lib/a.txt"), "{first}");
    let (_, second) = w.edit(&chat, &q, json!([edit_call("lib/a.txt", "alpha", "omega")]));
    let refused = w.svc.undo_changes(&chat, id(&first), None).unwrap();
    assert_eq!(refused["undone"], json!([]), "{refused}");
    assert!(w.exists("lib/a.txt"));
    // With the record gone the other branch's work can't be put back first: still refused.
    let task = w.data.0.join("checkpoints").join(id(&second));
    let aside = task.with_extension("aside");
    fs::rename(&task, &aside).unwrap();
    let refused = w.svc.undo_changes(&chat, id(&first), None).unwrap();
    let reason = refused["refused"][0]["reason"].as_str().unwrap();
    assert!(reason.contains("record is gone"), "{reason}");
    fs::rename(&aside, &task).unwrap();
    w.svc.undo_changes(&chat, id(&second), None).unwrap();
    w.svc.undo_changes(&chat, id(&first), None).unwrap();
    assert_eq!(w.read("src/a.txt"), "alpha\n");
}

#[test]
fn a_later_reply_on_the_same_line_keeps_the_rules_it_had() {
    let w = World::new();
    let (chat, _, first) = w.send(None, json!([edit_call("README.md", "4217", "1111")]));
    let (_, _, second) = w.send(Some(&chat), json!([edit_call("README.md", "1111", "2222")]));
    let refused = w.svc.undo_changes(&chat, id(&first), None).unwrap();
    let reason = refused["refused"][0]["reason"].as_str().unwrap();
    assert!(!reason.contains("another version"), "{reason}");
    w.svc.undo_changes(&chat, id(&second), None).unwrap();
    w.svc.undo_changes(&chat, id(&first), None).unwrap();
    assert!(w.read("README.md").contains("4217"));
}

#[test]
fn a_hidden_reply_is_not_undone_and_no_branch_changes_while_a_reply_is_waiting() {
    let w = World::new();
    let (chat, q, first) = w.send(None, json!([edit_call("README.md", "4217", "1111")]));
    let (_, second) = w.edit(&chat, &q, json!([]));
    w.svc
        .settings_store()
        .update(|s| Mode::Manual.save_chat(s, &chat))
        .unwrap();
    let (sink, rx) = World::channel();
    let text = question(json!([edit_call("src/a.txt", "alpha", "omega")]));
    w.svc.send(Some(&chat), &text, MODEL, sink).unwrap();
    let asked = until_asked(&rx);
    let busy = crate::chat::service::BUSY;
    assert_eq!(
        w.svc.undo_changes(&chat, id(&first), None),
        Err(busy.into())
    );
    assert_eq!(w.svc.show_branch(&chat, id(&first)), Err(busy.into()));
    assert_eq!(w.svc.switch_version(&chat, &q), Err(busy.into()));
    assert_eq!(
        w.try_again(&chat, Some(id(&second))).unwrap_err(),
        busy.to_owned()
    );
    assert!(w.read("README.md").contains("1111"));
    // The card still belongs to the branch it was asked in.
    let card = asked["id"].as_str().unwrap();
    assert_eq!(
        w.svc.answer_lookup_scoped(&chat, card, Answer::Deny),
        Ok(true)
    );
    until_saved(&rx);
    // Answered once: the same card can't approve anything in another branch.
    w.svc.show_branch(&chat, id(&first)).unwrap();
    assert_ne!(
        w.svc.answer_lookup_scoped(&chat, card, Answer::Once),
        Ok(true)
    );
    assert_eq!(w.read("src/a.txt"), "alpha\n");
}

#[test]
fn approvals_and_bypass_end_with_the_branch_and_the_page_is_told() {
    let w = World::new();
    let (chat, q, first) = w.send(None, json!([]));
    let engine = w.svc.permissions();
    let settings = || w.svc.settings_store().get().unwrap();
    let allow = || {
        engine.approve_for_chat(
            &chat,
            Capability::Read,
            "read_file",
            std::slice::from_ref(&w.p.dir),
        );
        w.svc
            .settings_store()
            .update(|s| Mode::Bypass.save_chat(s, &chat))
            .unwrap();
        engine.apply_mode(Some(&chat), Some(Mode::Bypass));
        assert_eq!(engine.mode_for(Some(&chat), &settings()), Mode::Bypass);
    };
    let ended = |note: &Value| {
        let note = note["permissionsNote"].as_str().expect("a note");
        assert!(note.contains("asked again"), "{note}");
        assert!(note.contains("Bypass permissions ended"), "{note}");
        assert!(engine.approvals_for(&chat).is_empty());
        assert_eq!(engine.mode_for(Some(&chat), &settings()), Mode::Manual);
    };
    // An edit: the new branch's own reply already runs without them.
    allow();
    let (start, second) = w.edit(&chat, &q, json!([]));
    ended(&start);
    assert_eq!(second["agent"]["mode"], "manual");
    allow();
    let (start, _) = w.try_again(&chat, None).unwrap();
    ended(&start);
    allow();
    ended(&w.svc.show_branch(&chat, id(&first)).unwrap());
    // Nothing to end: no note. Showing what is already shown ends nothing.
    let quiet = w.svc.show_branch(&chat, id(&second)).unwrap();
    assert!(quiet.get("permissionsNote").is_none(), "{quiet}");
    allow();
    let same = w.svc.show_branch(&chat, id(&second)).unwrap();
    assert!(same.get("permissionsNote").is_none());
    assert_eq!(engine.approvals_for(&chat).len(), 1);
}

#[test]
fn a_branch_brings_back_its_stricter_mode_and_never_a_wider_one() {
    let w = World::new();
    let mode = |m: Mode, chat: &str| {
        w.svc
            .settings_store()
            .update(|s| m.save_chat(s, chat))
            .unwrap();
    };
    let now = |chat: &str| {
        w.svc
            .permissions()
            .mode_for(Some(chat), &w.svc.settings_store().get().unwrap())
    };
    let (chat, q, _) = w.send(None, json!([]));
    mode(Mode::Plan, &chat);
    let (_, planned) = w.edit(&chat, &q, json!([]));
    assert_eq!(planned["agent"]["mode"], "plan");
    mode(Mode::Auto, &chat);
    let (_, auto) = w.edit(&chat, &q_now(&w, &chat), json!([]));
    assert_eq!(auto["agent"]["mode"], "auto");
    // Back to the planning branch: Plan again, and the page is told.
    let shown = w.svc.show_branch(&chat, id(&planned)).unwrap();
    assert_eq!(now(&chat), Mode::Plan);
    assert!(
        shown["permissionsNote"]
            .as_str()
            .unwrap()
            .contains("Plan again")
    );
    // The branch that ran in Auto does not give Auto back.
    let shown = w.svc.show_branch(&chat, id(&auto)).unwrap();
    assert_eq!(now(&chat), Mode::Plan);
    assert!(shown.get("permissionsNote").is_none());
}

/// The id of the last question shown.
fn q_now(w: &World, chat: &str) -> String {
    let got = w.svc.get(chat).unwrap();
    let messages = got["chat"]["messages"].as_array().unwrap();
    let last = messages.iter().rev().find(|m| m["role"] == "user").unwrap();
    id(last).to_owned()
}

#[test]
fn a_plan_can_be_approved_only_in_the_branch_that_shows_it() {
    let w = World::new();
    w.svc
        .settings_store()
        .update(|s| s.set("permissionMode", "plan"))
        .unwrap();
    let (chat, q, plan) = w.send(None, json!([]));
    assert_eq!(plan["agent"]["planReady"], true, "{plan}");
    let check = || {
        w.svc.send_message(
            Some(&chat),
            "Approved.",
            MODEL,
            &[],
            crate::chat::service::SendOptions {
                approves_plan: Some(id(&plan)),
                check_only: true,
                ..Default::default()
            },
            Box::new(|_| {}),
        )
    };
    assert!(check().is_ok());
    w.edit(&chat, &q, json!([]));
    assert_eq!(
        check().unwrap_err(),
        crate::chat::service::switch::PLAN_GONE
    );
    w.svc.show_branch(&chat, id(&plan)).unwrap();
    assert!(check().is_ok());
}

#[test]
fn replay_gives_the_steps_in_order_with_where_each_request_ended() {
    let w = World::new();
    let calls = json!([
        edit_call("README.md", "4217", "1111"),
        ["read_file", {"path": "src/a.txt"}]
    ]);
    let (chat, q, reply) = w.send(None, calls);
    let before = w.svc.get(&chat).unwrap();
    let got = w.svc.replay(&chat, id(&reply)).unwrap();
    assert_eq!(got["message"], reply);
    assert_eq!(got["undo"]["state"], "ok");
    assert_eq!(got["undo"]["steps"][0]["kind"], "modify");
    assert_eq!(got["undo"]["steps"][0]["undone"], false);
    let rounds = got["message"]["request"]["rounds"].as_array().unwrap();
    let content = reply["content"].as_str().unwrap();
    let thinking = reply["thinking"].as_str().unwrap();
    let cut = |text: &str, key: &str, i: usize| {
        text[..rounds[i][key].as_u64().unwrap() as usize].to_owned()
    };
    assert_eq!(cut(content, "textTo", 0), "Doing 0. ");
    let second = cut(content, "textTo", 1);
    assert!(second.ends_with("Doing 1. "), "{second}");
    assert!(content[second.len()..].contains("Done."), "{content}");
    assert_eq!(cut(thinking, "thinkingTo", 0), "Step 0. ");
    let second = cut(thinking, "thinkingTo", 1);
    assert!(second.ends_with("Step 1. "), "{second}");
    // Reading it changed nothing, and a hidden reply can be replayed too.
    assert_eq!(w.svc.get(&chat).unwrap(), before);
    assert!(w.read("README.md").contains("1111"));
    let (_, plain) = w.edit(&chat, &q, json!([]));
    assert_eq!(w.svc.replay(&chat, id(&reply)).unwrap()["message"], reply);
    let got = w.svc.replay(&chat, id(&plain)).unwrap();
    assert_eq!(got["undo"], json!({ "state": "none", "steps": [] }));
    // A record that was cleaned up is said to be gone, a broken one to be damaged.
    let task = w.data.0.join("checkpoints").join(id(&reply));
    fs::write(task.join("task.json"), "{").unwrap();
    assert_eq!(
        w.svc.replay(&chat, id(&reply)).unwrap()["undo"]["state"],
        "damaged"
    );
    fs::remove_dir_all(&task).unwrap();
    assert_eq!(
        w.svc.replay(&chat, id(&reply)).unwrap()["undo"]["state"],
        "gone"
    );
    assert!(w.svc.replay(&chat, &q).is_err(), "a question has no replay");
}

/// Switching to a version whose last reply had no workspace tools takes them away again.
#[test]
fn a_chat_only_version_gets_neither_the_tools_nor_the_mode_of_the_other_one() {
    use crate::permissions::model::ProfileId;
    let w = World::new();
    let engine = w.svc.permissions();
    let settings = || w.svc.settings_store().get().unwrap();
    let profile = |chat: &str| engine.profile_for(Some(chat), &settings()).0;
    let widen = |chat: &str| {
        engine.apply_raised_profile(Some(chat), ProfileId::Coding);
        w.svc
            .settings_store()
            .update(|s| Mode::Auto.save_chat(s, chat))
            .unwrap();
    };
    let (chat, _, agent) = w.send(None, json!([]));
    assert_eq!(agent["agent"]["mode"], "accept-edits");
    // The same line goes on in Chat Only: an older agent reply does not speak for it.
    engine
        .lower_profile(Some(&chat), ProfileId::ChatOnly, &settings())
        .unwrap();
    let (_, q2, plain) = w.send(Some(&chat), json!([]));
    assert!(plain.get("agent").is_none(), "{plain}");
    widen(&chat);
    let (_, wide) = w.edit(&chat, &q2, json!([]));
    assert_eq!(wide["agent"]["mode"], "auto");

    let shown = w.svc.show_branch(&chat, id(&plain)).unwrap();
    assert_eq!(profile(&chat), ProfileId::ChatOnly);
    assert_eq!(engine.mode_for(Some(&chat), &settings()), Mode::Manual);
    let note = shown["permissionsNote"].as_str().expect("a note");
    assert!(note.contains("Chat Only"), "{note}");
    // Going back to the version that had them never gives them back.
    let back = w.svc.show_branch(&chat, id(&wide)).unwrap();
    assert_eq!(profile(&chat), ProfileId::ChatOnly);
    assert_eq!(engine.mode_for(Some(&chat), &settings()), Mode::Manual);
    assert!(back.get("permissionsNote").is_none(), "{back}");
    // A stricter mode than Manual stays.
    w.svc
        .settings_store()
        .update(|s| Mode::Plan.save_chat(s, &chat))
        .unwrap();
    w.svc.show_branch(&chat, id(&plain)).unwrap();
    assert_eq!(engine.mode_for(Some(&chat), &settings()), Mode::Plan);
    // Try again and Edit continue what is shown, so they keep the profile it has.
    widen(&chat);
    w.edit(&chat, &q2, json!([]));
    assert_eq!(profile(&chat), ProfileId::Coding);
}

#[test]
fn the_files_check_reads_each_undo_record_once() {
    let w = World::new();
    let (chat, q, _) = w.send(None, json!([edit_call("README.md", "4217", "1000")]));
    let mut at = q;
    for n in 1..5 {
        let (old, new) = (format!("{}", 999 + n), format!("{}", 1000 + n));
        w.edit(&chat, &at, json!([edit_call("README.md", &old, &new)]));
        at = q_now(&w, &chat);
    }
    let (store, _) = w.svc.recovery_stores();
    let before = store.records_read();
    let files = w.svc.branch_files(&chat).unwrap();
    assert_eq!(files["replies"].as_array().unwrap().len(), 4);
    assert!(
        files["replies"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["canUndo"] == false),
        "{files}"
    );
    assert_eq!(store.records_read() - before, 5, "one read for each record");
}

#[test]
fn commands_of_another_version_are_named_by_their_reply() {
    let w = World::new();
    let (chat, q, first) = w.send(None, json!([]));
    w.svc
        .store()
        .update(&chat, |c| {
            c.messages_mut()[1].set(
                "lookups",
                JsonValue::from(
                    json!([{"id": "l", "tool": "run_command", "command": {"launched": true}}]),
                ),
            );
            true
        })
        .unwrap();
    assert_eq!(
        w.svc.branch_files(&chat).unwrap()["commandReplies"],
        json!([])
    );
    w.edit(&chat, &q, json!([]));
    let files = w.svc.branch_files(&chat).unwrap();
    assert_eq!(files["commands"], 1);
    assert_eq!(files["commandReplies"], json!([first["id"]]));
}
