//! Files on disk, and files from anywhere.

use super::super::model::{MAX_BOXES, MAX_BYTES, Refusal, Workflow};
use super::super::store::{Entry, MAX_RUNS, is_store_file, is_top_file};
use super::*;

fn refusal(v: &Value) -> String {
    match Workflow::parse(v.to_string().as_bytes()) {
        Err(Refusal::Bad(why)) => why,
        other => panic!("{other:?}"),
    }
}

fn file_of(case: &Case, id: &str) -> PathBuf {
    case.data.0.join("workflows").join(id).join("workflow.json")
}

#[test]
fn a_workflow_is_saved_renamed_copied_and_deleted() {
    let case = case();
    assert_eq!(case.svc.list().unwrap()["workflows"], json!([]));
    let made = case.svc.create("Mine", None).unwrap();
    let id = made["workflow"]["id"].as_str().unwrap().to_owned();
    // A name that is taken gets a number.
    let second = case.svc.create("mine", None).unwrap();
    assert_eq!(second["workflow"]["name"], "mine 2");
    case.svc.rename(&id, " Better ").unwrap();
    assert!(case.svc.rename(&id, "  ").is_err());
    // A late save from the page can't undo the rename.
    case.change(&id, &[text("a", "x")], &[]);
    let got = case.svc.get(&id).unwrap();
    assert_eq!(got["workflow"]["name"], "Better");
    assert_eq!(got["workflow"]["boxes"][0]["settings"]["text"], "x");
    let copy = case.svc.duplicate(&id).unwrap();
    assert_eq!(copy["name"], "Better copy");
    case.svc.delete(&id).unwrap();
    assert!(case.svc.get(&id).is_err());
    assert!(case.svc.delete(&id).is_err());
    let mut late = doc(&[], &[]);
    late["id"] = json!(id);
    assert!(case.svc.save(late).is_err(), "a save never brings one back");
    assert_eq!(case.svc.delete_all().unwrap(), 2);
    assert_eq!(case.svc.list().unwrap()["workflows"], json!([]));
    for bad in ["", "../x", "..", "0123", "C:\\x"] {
        assert!(case.svc.get(bad).is_err(), "{bad}");
        assert!(case.svc.delete(bad).is_err(), "{bad}");
    }
}

#[test]
fn looking_around_is_kept_but_is_not_a_change() {
    let case = case();
    let id = case.add(&[text("a", "x")], &[]);
    let mut w = case.svc.get(&id).unwrap()["workflow"].clone();
    w["view"] = json!({ "x": 40.0, "y": -12.0, "zoom": 0.5, "snap": true, "minimap": false });
    std::thread::sleep(std::time::Duration::from_millis(5));
    let saved = case.svc.save(w.clone()).unwrap();
    assert_eq!(saved["updatedAt"], w["updatedAt"]);
    assert_eq!(case.svc.get(&id).unwrap()["workflow"]["view"], w["view"]);
    w["boxes"][0]["x"] = json!(500.0);
    let saved = case.svc.save(w.clone()).unwrap();
    assert_ne!(saved["updatedAt"], w["updatedAt"]);
}

#[test]
fn a_damaged_file_is_kept_aside_and_a_newer_one_is_left_alone() {
    let case = case();
    let broken = case.add(&[text("a", "x")], &[]);
    let newer = case.add(&[text("a", "x")], &[]);
    fs::write(file_of(&case, &broken), "{ cut off").unwrap();
    let mut from_later = doc(&[], &[]);
    from_later["version"] = json!(9);
    from_later["name"] = json!("Later");
    fs::write(file_of(&case, &newer), from_later.to_string()).unwrap();
    let store = case.svc.store();
    let list = store.list().unwrap();
    assert_eq!(list.len(), 2);
    assert!(
        list.iter()
            .any(|e| matches!(e, Entry::Damaged { id, .. } if *id == broken))
    );
    assert!(
        list.iter()
            .any(|e| matches!(e, Entry::Newer { name, .. } if name == "Later"))
    );
    let names: Vec<String> = fs::read_dir(file_of(&case, &broken).parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(
        names.len() == 1 && names[0].starts_with("workflow.damaged-"),
        "{names:?}"
    );
    assert!(is_store_file(&names[0]), "it is in backups");
    // Neither is saved over.
    for id in [&broken, &newer] {
        let mut d = doc(&[], &[]);
        d["id"] = json!(id);
        assert!(case.svc.save(d).is_err());
    }
    assert!(
        fs::read_to_string(file_of(&case, &newer))
            .unwrap()
            .contains("Later")
    );
    // Deleting still works for both.
    assert_eq!(case.svc.delete_all().unwrap(), 2);
}

#[test]
fn only_this_stores_files_have_its_names() {
    let id = "0123456789abcdef01234567";
    assert!(is_store_file("workflow.json"));
    assert!(is_store_file(&format!("run-{id}.json")));
    assert!(is_store_file(&format!("run-{id}.damaged-1.json")));
    assert!(is_top_file("picks.json"));
    for no in [
        "run-x.json",
        "workflow.txt",
        "other.json",
        ".damaged-1.json",
    ] {
        assert!(!is_store_file(no), "{no}");
        assert!(!is_top_file(no), "{no}");
    }
}

#[test]
fn files_that_are_not_workflows_are_refused_in_words() {
    assert!(matches!(Workflow::parse(b"not json"), Err(Refusal::Bad(_))));
    assert!(refusal(&json!([])).contains("not an Observatory workflow"));
    assert!(refusal(&json!({ "nodes": [] })).contains("not an Observatory workflow"));
    assert!(refusal(&json!({ "format": "observatory-workflow" })).contains("version"));
    let mut later = doc(&[], &[]);
    later["version"] = json!(2);
    assert!(matches!(
        Workflow::parse(later.to_string().as_bytes()),
        Err(Refusal::Newer(_))
    ));
}

#[test]
fn hostile_files_are_refused() {
    // Too big, before it is read as JSON.
    let huge = vec![b' '; MAX_BYTES as usize + 1];
    assert!(matches!(Workflow::parse(&huge), Err(Refusal::Bad(w)) if w.contains("too big")));
    // More boxes than any workflow may have.
    let many: Vec<Value> = (0..=MAX_BOXES)
        .map(|i| node(&format!("b{i}"), "note", json!({})))
        .collect();
    assert!(refusal(&doc(&many, &[])).contains("too many boxes"));
    // Nested deeply: past what JSON reading allows, and past what a setting may.
    let deep = format!(
        "{{\"format\":\"observatory-workflow\",\"version\":1,\"name\":\"x\",\"boxes\":{}{}}}",
        "[".repeat(100_000),
        "]".repeat(100_000)
    );
    assert!(Workflow::parse(deep.as_bytes()).is_err());
    let mut v = json!(1);
    for _ in 0..20 {
        v = json!([v]);
    }
    let d = doc(&[node("a", "text", json!({ "text": v }))], &[]);
    assert!(refusal(&d).contains("nested too deeply"));
    let long = "x".repeat(200_001);
    assert!(refusal(&doc(&[text("a", &long)], &[])).contains("too much text"));
    // Ids that would be a path or a page's code, and ids used twice.
    for id in ["../a", "a b", "", "<img>", "a/b", &"x".repeat(41)] {
        assert!(refusal(&doc(&[text(id, "")], &[])).contains("id"), "{id}");
    }
    assert!(refusal(&doc(&[text("a", ""), text("a", "")], &[])).contains("share an id"));
    for (key, value) in [
        ("x", json!(1e300)),
        ("title", json!("two\nlines")),
        ("color", json!("red;} body{")),
        ("type", json!("a b")),
    ] {
        let mut d = doc(&[text("a", "")], &[]);
        d["boxes"][0][key] = value;
        refusal(&d);
    }
}

#[test]
fn bad_wires_are_refused() {
    let boxes = [text("a", ""), out()];
    assert!(refusal(&doc(&boxes, &["a.text>gone.value"])).contains("not there"));
    let twice = doc(&boxes, &["a.text>out.value", "a.text>out.value"]);
    assert!(refusal(&twice).contains("same input"));
    let mut d = doc(&boxes, &["a.text>out.value"]);
    d["wires"][0]["point"] = json!("p");
    assert!(refusal(&d).contains("bend"));
    // Bends that follow each other in a circle would never be drawn to an end.
    d["points"] = json!([
        { "id": "p", "x": 0, "y": 0, "parent": "q" }, { "id": "q", "x": 0, "y": 0, "parent": "p" },
    ]);
    assert!(refusal(&d).contains("circle"));
    d["points"][1]["parent"] = Value::Null;
    assert!(Workflow::from_value(d).is_ok());
}

/// Boxes from another version stay as they are, so nothing is lost by opening and saving.
#[test]
fn an_unknown_box_is_kept_whole() {
    let case = case();
    let odd = node("odd", "image", json!({ "steps": 20, "deep": { "a": [1] } }));
    let got = case
        .svc
        .import_text(&doc(std::slice::from_ref(&odd), &[]).to_string())
        .unwrap();
    assert_eq!(got["unknown"], json!(["image"]));
    let id = got["id"].as_str().unwrap();
    let w = case.svc.get(id).unwrap()["workflow"].clone();
    assert_eq!(w["boxes"][0]["settings"], odd["settings"]);
}

#[test]
fn an_exported_file_holds_nothing_about_this_pc_and_comes_back() {
    let case = case();
    let notes = case.write("notes.md", "private");
    let pick = case.pick(PickKind::File, &notes);
    let id = case.add(
        &[
            node("f", "file", json!({ "file": pick })),
            node(
                "k",
                "knowledge",
                json!({ "collections": ["0123456789abcdef01234567"] }),
            ),
            node("m", "ask", json!({ "model": "small:1b", "prompt": "Hi" })),
            node("c", "chat", json!({ "chat": "0123456789abcdef01234567" })),
        ],
        &[],
    );
    case.dialog.next(case.mine.0.join("out.json"));
    case.svc.export(&id).unwrap();
    let file = fs::read_to_string(case.mine.0.join("out.json")).unwrap();
    for no in ["notes.md", "pick", "0123456789abcdef01234567", id.as_str()] {
        assert!(!file.contains(no), "{no} is in the export");
    }
    assert!(file.contains("small:1b"));
    case.dialog.next(case.mine.0.join("out.json"));
    let back = case.svc.import().unwrap();
    assert_eq!(back["name"], "Test 2");
    // Cancelling either dialog changes nothing.
    assert_eq!(case.svc.import().unwrap(), Value::Null);
    assert_eq!(case.svc.export(&id).unwrap(), Value::Null);
}

#[test]
fn choices_nobody_uses_are_forgotten() {
    let case = case();
    let kept = case.pick(PickKind::File, case.write("a.txt", "a"));
    let same = case.pick(PickKind::File, case.mine.0.join("a.txt"));
    assert_eq!(kept, same, "the same file keeps its id");
    case.pick(PickKind::File, case.write("b.txt", "b"));
    case.add(&[node("f", "file", json!({ "file": kept }))], &[]);
    let store = case.svc.store();
    assert_eq!(store.picks().unwrap().len(), 2);
    store.forget_unused_picks().unwrap();
    assert_eq!(store.picks().unwrap().len(), 1);
}

#[test]
fn runs_are_kept_up_to_a_limit() {
    let case = case();
    let id = case.add(&[text("a", "x"), out()], &["a.text>out.value"]);
    let store = case.svc.store();
    let mut ids = Vec::new();
    for n in 0..MAX_RUNS + 3 {
        let run = observatory_chats::new_chat_id();
        store
            .save_run(&id, &run, &json!({ "run": run, "outcome": "done", "n": n }))
            .unwrap();
        ids.push(run);
        // File times order them.
        std::thread::sleep(Duration::from_millis(15));
    }
    let kept = store.runs(&id).unwrap();
    assert_eq!(kept.len(), MAX_RUNS);
    assert_eq!(kept[0]["run"], json!(ids.last().unwrap()));
    assert!(store.run(&id, &ids[0]).is_err());
    assert!(store.run(&id, "../workflow").is_err());
    // Nothing is kept for one that is gone.
    case.svc.delete(&id).unwrap();
    store.save_run(&id, &ids[0], &json!({})).unwrap();
    assert!(!case.data.0.join("workflows").join(&id).exists());
}

/// The record of a run that showed more than a backup takes in one file. Each character here is
/// six in the file.
#[test]
fn a_run_that_shows_very_much_still_goes_into_a_backup() {
    const BOXES: usize = 60;
    let case = case();
    let mut boxes = vec![text("a", &"\u{1}".repeat(200_000))];
    let mut wires = Vec::new();
    for i in 0..BOXES {
        boxes.push(node(&format!("s{i}"), "show", json!({})));
        wires.push(format!("a.text>s{i}.value"));
    }
    let wires: Vec<&str> = wires.iter().map(String::as_str).collect();
    let id = case.add(&boxes, &wires);
    let done = case.run_fine(&id);
    // In memory too: the first are whole, the last are shortened and say so.
    let held: usize = (0..BOXES)
        .map(|i| shown(&done, &format!("s{i}")).len())
        .sum();
    assert!(held < 9 * 1024 * 1024, "{held}");
    assert_eq!(shown(&done, "s0").len(), 200_000);
    assert_eq!(done["boxes"]["s59"]["cut"], true);
    let run = done["run"].as_str().unwrap();
    let kept = case
        .data
        .0
        .join("workflows")
        .join(&id)
        .join(format!("run-{run}.json"));
    assert!(fs::metadata(kept).unwrap().len() <= 32 * 1024 * 1024);
    assert_eq!(case.svc.store().run(&id, run).unwrap()["cut"], true);
    let out = TempDir::in_workspace();
    let made = crate::data::backup::write(
        &case.data.0,
        &out.0,
        "Observatory-backup-20261224-120000",
        "manual",
        &std::collections::BTreeMap::new(),
        &crate::data::backup::NoLocks,
    )
    .unwrap();
    assert!(made.verified);
}

/// Whatever a record holds, what is written keeps when it ran and how it ended.
#[test]
fn a_record_that_can_not_be_shortened_keeps_how_it_ended() {
    let case = case();
    let id = case.add(&[out()], &[]);
    let run = observatory_chats::new_chat_id();
    let many = vec![json!({ "text": "\u{1}".repeat(59) }); 120_000];
    let record = json!({ "run": run, "outcome": "done", "requests": many });
    case.svc.store().save_run(&id, &run, &record).unwrap();
    let kept = case.svc.store().run(&id, &run).unwrap();
    assert_eq!(
        (&kept["outcome"], &kept["run"]),
        (&json!("done"), &json!(run))
    );
    assert_eq!(
        (&kept["cut"], &kept["requests"]),
        (&json!(true), &json!([]))
    );
}

/// What can be saved here can be exported and imported again.
#[test]
fn a_file_as_big_as_a_workflow_may_be_is_imported() {
    let case = case();
    let boxes: Vec<Value> = (0..22)
        .map(|i| text(&format!("t{i}"), &"x".repeat(200_000)))
        .collect();
    let id = case.add(&boxes, &[]);
    let path = case.mine.0.join("big.json");
    case.dialog.next(&path);
    case.svc.export(&id).unwrap();
    assert!(fs::metadata(&path).unwrap().len() > 4 * 1024 * 1024);
    case.dialog.next(&path);
    assert!(case.svc.import().unwrap()["id"].is_string());
}
