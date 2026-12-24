//! Every starter workflow, from the gallery to its last box.

use super::super::{catalogue, templates};
use super::*;
use std::collections::HashMap;

/// Puts `settings` into the box `id` of a saved workflow.
fn choose(case: &Case, id: &str, at: &str, settings: Value) {
    let mut w = case.svc.get(id).unwrap()["workflow"].clone();
    let b = w["boxes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|b| b["id"] == at)
        .unwrap();
    for (key, value) in settings.as_object().unwrap() {
        b["settings"][key] = value.clone();
    }
    case.svc.save(w).unwrap();
}

fn from(case: &Case, template: &str) -> String {
    let made = case.svc.create("", Some(template)).unwrap();
    made["workflow"]["id"].as_str().unwrap().to_owned()
}

/// Boxes that need a choice say so, so a new template tells me what to do first.
fn needs(case: &Case, id: &str, first: &str) {
    let problems = case.problems(id);
    assert!(
        problems.iter().any(|p| p.starts_with(first)),
        "{problems:?}"
    );
}

#[test]
fn every_template_is_whole_and_uses_only_what_there_is() {
    let list = templates::list();
    assert_eq!(list.len(), 5);
    for t in &list {
        let id = t["id"].as_str().unwrap();
        let w = templates::get(id).unwrap();
        assert!(!w.name.is_empty() && !w.description.is_empty(), "{id}");
        assert!(
            w.boxes.iter().any(|b| b.kind == "note"),
            "{id} explains itself"
        );
        for b in &w.boxes {
            let kind = catalogue::find(&b.kind).unwrap_or_else(|| panic!("{id}: {}", b.kind));
            for key in b.settings.keys() {
                assert!(kind.settings.iter().any(|s| s.id == key), "{id}: {key}");
            }
            // The owner of this PC chooses the model and the files.
            for key in ["model", "file", "folder", "collections", "chat"] {
                assert!(!b.settings.contains_key(key), "{id}: {key}");
            }
        }
        for wire in &w.wires {
            let find = |at: &str| w.boxes.iter().find(|b| b.id == at).unwrap();
            let out = catalogue::sockets(find(&wire.from.0)).unwrap();
            let into = catalogue::sockets(find(&wire.to.0)).unwrap();
            let (out, into) = (out.output(&wire.from.1), into.input(&wire.to.1));
            assert!(
                out.unwrap().kind.fits(into.unwrap().kind),
                "{id}: {}",
                wire.id
            );
        }
    }
    assert!(templates::get("../x").is_none());
}

#[test]
fn a_folder_of_notes_becomes_one_report() {
    let case = case();
    case.write("in/a.md", "Alpha notes");
    case.write("in/b.txt", "Beta notes");
    let id = from(&case, "folder-report");
    needs(&case, &id, "folder: Choose a folder");
    let folder = case.pick(PickKind::Folder, case.mine.0.join("in"));
    choose(&case, &id, "folder", json!({ "folder": folder }));
    let done = case.run_fine(&id);
    assert_eq!(shown(&done, "show"), "Answer 3.");
    let bodies = case.fake.chat_bodies();
    assert_eq!(bodies.len(), 3);
    let last = bodies[2]["messages"].to_string();
    assert!(last.contains("a.md") && last.contains("Answer 1.") && last.contains("Answer 2."));
}

#[test]
fn a_question_is_answered_from_my_knowledge() {
    let case = case();
    case.write("keeper.md", "The keeper paints the railing every spring.");
    let collection = case.collection("Lighthouse");
    let id = from(&case, "ask-knowledge");
    needs(&case, &id, "search: Choose a collection");
    choose(&case, &id, "search", json!({ "collections": [collection] }));
    case.go(Start {
        id,
        variables: HashMap::from([(
            "question".to_owned(),
            json!("When does the keeper paint the railing?"),
        )]),
        ..Start::default()
    });
    let done = case.finish();
    assert_eq!(done["outcome"], "done", "{done:#}");
    let page = shown(&done, "show");
    assert!(
        page.starts_with("Answer 1.") && page.contains("- keeper.md"),
        "{page}"
    );
    let sent = case.fake.chat_bodies()[0]["messages"].to_string();
    assert!(sent.contains("every spring"));
}

#[test]
fn a_draft_is_judged_and_written_again() {
    let case = case();
    let id = from(&case, "draft-critique");
    case.go(Start {
        id,
        variables: HashMap::from([("task".to_owned(), json!("A letter to the landlord"))]),
        ..Start::default()
    });
    let done = case.finish();
    assert_eq!(shown(&done, "show"), "Answer 3.");
    assert_eq!(shown(&done, "points"), "Answer 2.");
    let last = case.fake.chat_bodies()[2]["messages"].to_string();
    assert!(last.contains("Answer 1.") && last.contains("Answer 2."));
}

#[test]
fn files_are_sorted_into_kinds() {
    let case = case();
    case.write("in/a.md", "Invoice");
    case.write("in/b.md", "Meeting");
    let id = from(&case, "sort-files");
    let folder = case.pick(PickKind::Folder, case.mine.0.join("in"));
    choose(&case, &id, "folder", json!({ "folder": folder }));
    let done = case.run_fine(&id);
    let table = shown(&done, "show");
    assert!(
        table.contains("| Work | a.md |\n| Work | b.md |"),
        "{table}"
    );
}

#[test]
fn facts_from_documents_become_a_table() {
    let case = case();
    case.write("in/a.md", "Invoice from Ada");
    let id = from(&case, "fields-table");
    let folder = case.pick(PickKind::Folder, case.mine.0.join("in"));
    choose(&case, &id, "folder", json!({ "folder": folder }));
    let done = case.run_fine(&id);
    let table = shown(&done, "show");
    assert!(
        table.contains("| a.md | the title | the from | the date | the amount |"),
        "{table}"
    );
}
