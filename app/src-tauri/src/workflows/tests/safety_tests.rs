//! What a workflow may not do, and what it has to ask.

use super::super::boxes::Fail;
use super::super::boxes::model::REMOTE_FILES;
use super::super::files::{How, check_target, write};
use super::super::run::{Cap, MAX_ASKED, MAX_NEW_CHATS, MAX_WRITES, Spent};
use super::*;
use crate::test_support::both_kinds;
use std::collections::BTreeSet;

fn keys(answer: &Value) -> BTreeSet<String> {
    answer["review"]["abilities"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer:#}"))
        .iter()
        .map(|a| a["key"].as_str().unwrap().to_owned())
        .collect()
}

fn try_start(case: &Case, id: &str, agreed: Option<BTreeSet<String>>) -> Value {
    case.svc
        .start(Start {
            id: id.to_owned(),
            agreed,
            ..Start::default()
        })
        .unwrap()
}

#[test]
fn the_first_run_and_every_new_ability_asks() {
    let case = case();
    let file = case.pick(PickKind::Save, case.mine.0.join("out.md"));
    let boxes = |prompt: &str, file: &Value| {
        [
            node("m", "ask", json!({ "prompt": prompt })),
            node("s", "save", json!({ "file": file })),
        ]
    };
    let id = case.add(&boxes("Go", &file), &["m.text>s.text"]);
    let first = try_start(&case, &id, None);
    let abilities = &first["review"]["abilities"];
    // What changes a file comes first, and it names the exact file.
    assert_eq!(abilities[0]["care"], true);
    assert!(abilities[0]["text"].as_str().unwrap().contains("out.md"));
    assert!(abilities[1]["text"].as_str().unwrap().contains("small:1b"));
    // A yes to something else is no yes.
    let half = BTreeSet::from([abilities[1]["key"].as_str().unwrap().to_owned()]);
    assert!(try_start(&case, &id, Some(half))["review"].is_object());
    assert_eq!(asked(&case.fake), 0);
    assert!(try_start(&case, &id, Some(keys(&first)))["run"].is_string());
    case.finish();
    // Agreed once: another prompt asks nothing, another file does.
    case.change(&id, &boxes("Go on", &file), &["m.text>s.text"]);
    assert!(try_start(&case, &id, None)["run"].is_string());
    case.finish();
    let other = case.pick(PickKind::Save, case.mine.0.join("other.md"));
    case.change(&id, &boxes("Go on", &other), &["m.text>s.text"]);
    assert!(try_start(&case, &id, None)["review"].is_object());
    // So does a file that is replaced where it was added to before.
    let mut how = boxes("Go on", &file);
    how[1]["settings"]["how"] = json!("add");
    case.change(&id, &how, &["m.text>s.text"]);
    assert!(try_start(&case, &id, None)["review"].is_object());
}

#[test]
fn an_imported_workflow_asks_even_when_it_can_do_nothing() {
    let case = case();
    let plain = doc(&[text("a", "x"), out()], &["a.text>out.value"]);
    let mine = case.add(&[text("a", "x"), out()], &["a.text>out.value"]);
    assert!(try_start(&case, &mine, None)["run"].is_string());
    case.finish();
    let got = case.svc.import_text(&plain.to_string()).unwrap();
    let id = got["id"].as_str().unwrap();
    let first = try_start(&case, id, None);
    assert_eq!(first["review"]["imported"], true);
    assert_eq!(keys(&first), BTreeSet::new());
    // A copy made before anyone agreed is just as unknown.
    let copy = case.svc.duplicate(id).unwrap();
    let copy = copy["id"].as_str().unwrap();
    assert!(try_start(&case, copy, None)["review"].is_object());
    assert!(try_start(&case, id, Some(BTreeSet::new()))["run"].is_string());
    case.finish();
    assert!(try_start(&case, id, None)["run"].is_string());
    case.finish();
}

/// A choice is only ever an id that this PC gave out. A file from somewhere else can't bring one.
#[test]
fn an_imported_workflow_brings_no_file_with_it() {
    let case = case();
    let own = case.write("private.txt", "mine");
    let pick = case.pick(PickKind::File, &own);
    let theirs = doc(
        &[
            node("f", "file", json!({ "file": pick })),
            node("s", "save", json!({ "file": { "pick": "C:\\Windows\\x" } })),
            node(
                "k",
                "knowledge",
                json!({ "collections": ["0123456789abcdef01234567"] }),
            ),
            node("u", "unknown", json!({ "x": pick })),
        ],
        &["f.text>s.text"],
    );
    let got = case.svc.import_text(&theirs.to_string()).unwrap();
    assert_eq!(got["choices"], 3);
    let id = got["id"].as_str().unwrap();
    let w = case.svc.get(id).unwrap()["workflow"].to_string();
    assert!(!w.contains("pick"), "{w}");
    let problems = case.problems(id);
    assert_eq!(
        problems,
        [
            "f: Choose a file for this box.",
            "s: Choose where this box saves."
        ]
    );
    // An id of the wrong kind counts as none: a file to read never becomes one to write.
    let id = case.add(
        &[text("a", "x"), node("s", "save", json!({ "file": pick }))],
        &["a.text>s.text"],
    );
    assert_eq!(case.problems(&id), ["s: Choose where this box saves."]);
    assert_eq!(fs::read_to_string(own).unwrap(), "mine");
}

#[test]
fn files_are_written_only_where_the_workspace_rules_allow() {
    let case = case();
    let dir = &case.mine.0;
    let why = |p: &Path| check_target(p).unwrap_err();
    for secret in [".env", "id_rsa", "server.pem", "credentials.json"] {
        why(&dir.join(secret));
        case.dialog.next(dir.join(secret));
        assert!(
            case.svc.pick(PickKind::Save, "").is_err(),
            "{secret} can't be chosen"
        );
    }
    why(&dir.join("not there").join("x.md"));
    why(Path::new("relative.md"));
    #[cfg(windows)]
    for system in [
        "C:\\Windows\\x.txt",
        "C:\\x.txt",
        "C:\\Program Files\\x.txt",
        "\\\\server\\share\\x.txt",
        "\\\\.\\pipe\\x",
        "C:\\Users\\Public\\x.txt:stream",
    ] {
        why(Path::new(system));
    }
    #[cfg(not(windows))]
    for system in ["/etc/x.txt", "/x.txt"] {
        why(Path::new(system));
    }
    // A choice that was fine is checked again when it is used.
    fs::create_dir(dir.join("sub")).unwrap();
    let file = case.pick(PickKind::Save, dir.join("sub").join("x.md"));
    let id = case.add(
        &[text("a", "x"), node("s", "save", json!({ "file": file }))],
        &["a.text>s.text"],
    );
    case.run_fine(&id);
    fs::remove_dir_all(dir.join("sub")).unwrap();
    assert!(case.problems(&id)[0].contains("can’t save there"));
    // A folder with the file's name is not written to.
    fs::create_dir(dir.join("dir.md")).unwrap();
    assert!(write(&dir.join("dir.md"), "x", How::Replace).is_err());
}

#[test]
fn a_link_is_never_written_through_or_read() {
    let case = case();
    let elsewhere = TempDir::in_workspace();
    fs::write(elsewhere.0.join("x.md"), "theirs").unwrap();
    let link = case.mine.0.join("link");
    if !crate::test_support::junction_or_skip(&link, &elsewhere.0, "workflow files") {
        return;
    }
    assert!(check_target(&link.join("x.md")).is_err());
    assert!(write(&link.join("x.md"), "mine", How::Replace).is_err());
    assert!(super::super::files::read_file(&link.join("x.md"), 1_000).is_err());
    assert_eq!(
        fs::read_to_string(elsewhere.0.join("x.md")).unwrap(),
        "theirs"
    );
    // A folder that is swapped for a link after it was chosen.
    let sub = case.mine.0.join("sub");
    fs::create_dir(&sub).unwrap();
    let file = case.pick(PickKind::Save, sub.join("x.md"));
    let id = case.add(
        &[
            text("a", "mine"),
            node("s", "save", json!({ "file": file })),
        ],
        &["a.text>s.text"],
    );
    fs::remove_dir(&sub).unwrap();
    assert!(crate::test_support::junction(&sub, &elsewhere.0));
    assert!(case.problems(&id)[0].contains("can’t save there"));
    assert_eq!(
        fs::read_to_string(elsewhere.0.join("x.md")).unwrap(),
        "theirs"
    );
}

/// Another name for a file somewhere else is left alone.
#[test]
fn a_hard_link_is_not_changed() {
    let case = case();
    let one = case.write("one.md", "kept");
    let two = case.mine.0.join("two.md");
    fs::hard_link(&one, &two).unwrap();
    assert!(
        write(&two, "x", How::Replace)
            .unwrap_err()
            .contains("hard link")
    );
    assert_eq!(fs::read_to_string(one).unwrap(), "kept");
}

/// Nor is it read: it may be a file the rules would refuse under its own name.
#[test]
fn a_hard_link_is_not_read() {
    let case = case();
    let elsewhere = TempDir::in_workspace();
    fs::write(elsewhere.0.join("theirs.txt"), "secret").unwrap();
    case.write("own.txt", "mine");
    let linked = case.mine.0.join("linked.txt");
    fs::hard_link(elsewhere.0.join("theirs.txt"), &linked).unwrap();
    let file = case.pick(PickKind::File, &linked);
    let why = case.fails(
        &[node("f", "file", json!({ "file": file })), out()],
        &["f.text>out.value"],
    );
    assert!(why.contains("hard link"), "{why}");
    let folder = case.pick(PickKind::Folder, &case.mine.0);
    let id = case.add(
        &[node("f", "folder", json!({ "folder": folder })), out()],
        &["f.files>out.value"],
    );
    let done = case.run_fine(&id);
    let read = shown(&done, "out");
    assert!(read.contains("mine") && !read.contains("secret"), "{read}");
    assert!(log(&done).contains("Left out linked.txt: It has a second name"));
}

/// What I agreed to was one model on one computer. Settings may change while a run is going.
#[test]
fn a_run_keeps_to_the_model_it_started_with() {
    both_kinds(|kind| {
        let case = case();
        let remote = ollama();
        let id = case.add(
            &[
                node("q", "ask-me", json!({ "question": "Go on?" })),
                node("m", "ask", json!({ "prompt": "{{x}}" })),
                out(),
            ],
            &["q.text>m.slot.x", "m.text>out.value"],
        );
        case.start(&id);
        let ask = case.question();
        let (_, model) = case.use_remote(kind, &remote);
        case.settings
            .update(|s| s.set("model", json!(model)))
            .unwrap();
        case.svc
            .answer(ask["id"].as_str().unwrap(), true, "hello")
            .unwrap();
        let done = case.finish();
        assert_eq!(done["outcome"], "failed", "{done:#}");
        let why = done["error"].as_str().unwrap();
        assert!(
            why.contains("not the one it was when the run started"),
            "{why}"
        );
        assert_eq!(asked(&remote) + asked(&case.fake), 0);
    });
}

#[test]
fn a_run_does_only_so_much() {
    for (cap, most) in [
        (Cap::Ask, MAX_ASKED),
        (Cap::NewChat, MAX_NEW_CHATS),
        (Cap::Write, MAX_WRITES),
    ] {
        let spent = Spent::default();
        assert!((0..most).all(|_| spent.take(cap).is_ok()));
        assert!(matches!(spent.take(cap), Err(Fail::Limit(_))));
    }
    // In a run: the chats before the limit are there, and no more.
    let case = case();
    let things = vec!["x"; MAX_NEW_CHATS + 5].join("\n");
    let why = case.fails(
        &[
            text("a", &things),
            node("s", "split", json!({})),
            node("l", "loop", json!({ "most": 100 })),
            node("c", "chat", json!({})),
        ],
        &["a.text>s.text", "s.list>l.list", "l.item>c.text"],
    );
    assert!(why.contains("the most one run may"), "{why}");
    assert_eq!(case.chat.store().list().unwrap().len(), MAX_NEW_CHATS);
}

/// "Leave it out and go on" is for things that fail, not for a run that did too much.
#[test]
fn a_limit_ends_the_run_in_loops_that_leave_failures_out() {
    let kinds = [
        (
            "ask",
            json!({ "prompt": "{{x}}" }),
            "slot.x",
            MAX_ASKED,
            "asked a model 500 times",
        ),
        (
            "chat",
            json!({}),
            "text",
            MAX_NEW_CHATS,
            "started a new chat 50 times",
        ),
        (
            "save",
            json!({ "how": "add" }),
            "text",
            MAX_WRITES,
            "added to a chat 500 times",
        ),
    ];
    for (kind, mut settings, socket, most, said) in kinds {
        let case = case();
        let file = case.mine.0.join("out.md");
        if kind == "save" {
            settings["file"] = case.pick(PickKind::Save, &file);
        }
        // Two loops, one in the other. The limit comes in the second of three rounds.
        let half = most / 2 + 5;
        let line = |n: usize| {
            let words: Vec<String> = (0..half).map(|i| format!("w{n}-{i}")).collect();
            words.join(",")
        };
        let lines = [line(0), line(1), line(2)].join("\n");
        let skip = json!({ "most": 1000, "failed": "skip" });
        let mut boxes = vec![
            text("a", &lines),
            node("s", "split", json!({})),
            node("l", "loop", skip.clone()),
            node("t", "split", json!({ "at": "mark", "mark": "," })),
            node("k", "loop", skip),
            node("b", kind, settings),
        ];
        let to_box = format!("k.item>b.{socket}");
        let mut wires = vec![
            "a.text>s.text",
            "s.list>l.list",
            "l.item>t.text",
            "t.list>k.list",
            &to_box,
        ];
        if kind == "ask" {
            boxes.push(out());
            wires.extend([
                "b.text>k.result",
                "k.results>l.result",
                "l.results>out.value",
            ]);
        }
        let id = case.add(&boxes, &wires);
        let done = case.run(&id);
        assert_eq!(done["outcome"], "failed", "{kind}");
        let why = done["error"].as_str().unwrap();
        assert!(
            why.contains(said) && why.contains("the most one run may"),
            "{why}"
        );
        assert_eq!(done["boxes"]["b"]["state"], "failed");
        assert_eq!(done["boxes"]["l"]["progress"]["done"], 1, "no third round");
        let did = match kind {
            "ask" => case.fake.chat_bodies().len(),
            "chat" => case.chat.store().list().unwrap().len(),
            _ => std::fs::read_to_string(&file).unwrap().matches('w').count(),
        };
        assert_eq!(did, most, "{kind}");
    }
}

#[test]
fn a_pattern_that_is_too_big_is_refused_before_the_run() {
    let case = case();
    let groups = json!({ "pattern": "(a)".repeat(33) });
    let long = json!({ "test": "matches", "than": "a".repeat(2_001) });
    let id = case.add(
        &[
            text("a", "x"),
            node("x", "extract", groups),
            node("i", "if", long),
            node("m", "merge", json!({})),
            out(),
        ],
        &[
            "a.text>x.text",
            "a.text>i.value",
            "x.first>m.in.1",
            "i.yes>m.in.2",
            "m.value>out.value",
        ],
    );
    let mut problems = case.problems(&id);
    problems.sort();
    assert!(
        problems[0].starts_with("i: This pattern is too long"),
        "{problems:?}"
    );
    assert!(
        problems[1].starts_with("x: This pattern has too many groups"),
        "{problems:?}"
    );
}

#[test]
fn the_question_says_how_often_a_loop_may_go_round() {
    let case = case();
    let boxes = |outer: u32, inner: u32| {
        [
            text("a", "x"),
            node("s", "split", json!({})),
            node("l", "loop", json!({ "most": outer })),
            node("t", "split", json!({})),
            node("k", "loop", json!({ "most": inner })),
            node("m", "ask", json!({ "prompt": "{{x}}" })),
            out(),
        ]
    };
    let wires = [
        "a.text>s.text",
        "s.list>l.list",
        "l.item>t.text",
        "t.list>k.list",
        "k.item>m.slot.x",
        "m.text>k.result",
        "k.results>l.result",
        "l.results>out.value",
    ];
    let id = case.add(&boxes(20, 100), &wires);
    let first = try_start(&case, &id, None);
    assert!(keys(&first).contains("loop:2000"), "{first:#}");
    assert!(first.to_string().contains("up to 2,000 times"));
    assert!(try_start(&case, &id, Some(keys(&first)))["run"].is_string());
    case.finish();
    // Fewer times asks nothing, more does.
    case.change(&id, &boxes(20, 50), &wires);
    assert!(try_start(&case, &id, None)["run"].is_string());
    case.finish();
    case.change(&id, &boxes(21, 100), &wires);
    assert!(try_start(&case, &id, None)["review"].is_object());
}

#[test]
fn reading_more_of_the_same_folder_asks_again() {
    let case = case();
    case.write("a.md", "one");
    let folder = case.pick(PickKind::Folder, &case.mine.0);
    let of = |endings: &str, inside: bool, most: u32| {
        let s = json!({
            "folder": folder, "endings": endings, "inside": inside, "most": most,
        });
        [node("f", "folder", s), out()]
    };
    let boxes = |endings: &str, inside: bool| of(endings, inside, 50);
    let wires = ["f.files>out.value"];
    let id = case.add(&boxes(".md", false), &wires);
    let first = try_start(&case, &id, None);
    let says = first["review"]["abilities"][0]["text"].as_str().unwrap();
    assert!(says.ends_with("(only .md), 50 at most"), "{says}");
    assert!(try_start(&case, &id, Some(keys(&first)))["run"].is_string());
    case.finish();
    for (endings, inside) in [("", false), (".md .txt", false), (".md", true)] {
        case.change(&id, &boxes(endings, inside), &wires);
        assert!(try_start(&case, &id, None)["review"].is_object());
    }
    let deep = try_start(&case, &id, None).to_string();
    assert!(deep.contains("and the folders in it (only .md)"), "{deep}");
    case.change(&id, &of(".md", false, 1000), &wires);
    let more = try_start(&case, &id, None).to_string();
    assert!(more.contains("(only .md), 1,000 at most"), "{more}");
    // The same endings written another way are the same.
    case.change(&id, &boxes("*.MD, .md", false), &wires);
    assert!(try_start(&case, &id, None)["run"].is_string());
    case.finish();
}

#[test]
fn text_from_files_never_goes_to_another_computer() {
    both_kinds(|kind| {
        let case = case();
        let remote = ollama();
        let (_, model) = case.use_remote(kind, &remote);
        let file = case.pick(PickKind::File, case.write("a.txt", "private"));
        let far = |settings: Value| {
            let mut s = settings;
            s["model"] = json!(model);
            s
        };
        // Straight, through other boxes, and only as a condition.
        let ways: [(&[Value], &[&str]); 3] = [
            (
                &[
                    node("f", "file", json!({ "file": file })),
                    node("m", "summarise", far(json!({}))),
                    out(),
                ],
                &["f.text>m.text", "m.text>out.value"],
            ),
            (
                &[
                    node("f", "file", json!({ "file": file })),
                    node("near", "ask", json!({ "prompt": "{{x}}" })),
                    node("m", "ask", far(json!({ "prompt": "{{x}}" }))),
                    out(),
                ],
                &[
                    "f.text>near.slot.x",
                    "near.text>m.slot.x",
                    "m.text>out.value",
                ],
            ),
            (
                &[
                    node("f", "file", json!({ "file": file })),
                    text("t", "hello"),
                    node("i", "if", json!({ "test": "contains", "than": "priv" })),
                    node("m", "ask", far(json!({ "prompt": "{{x}}" }))),
                    out(),
                ],
                &[
                    "f.text>i.value",
                    "t.text>i.pass",
                    "i.yes>m.slot.x",
                    "m.text>out.value",
                ],
            ),
        ];
        for (boxes, wires) in ways {
            let id = case.add(boxes, wires);
            let problems = case.problems(&id);
            assert_eq!(problems.len(), 1);
            assert!(problems[0].starts_with("m: "));
            assert!(problems[0].contains(REMOTE_FILES), "{problems:?}");
        }
        assert_eq!(asked(&remote) + asked(&case.fake), 0);
    });
}

#[test]
fn typed_text_goes_to_another_computer_only_after_i_agreed() {
    both_kinds(|kind| {
        let case = case();
        let remote = ollama();
        let (origin, model) = case.use_remote(kind, &remote);
        let boxes = [
            node("m", "ask", json!({ "model": model, "prompt": "Hello" })),
            out(),
        ];
        let id = case.add(&boxes, &["m.text>out.value"]);
        let first = try_start(&case, &id, None);
        let ability = &first["review"]["abilities"][0];
        assert_eq!(ability["care"], true);
        let says = ability["text"].as_str().unwrap();
        assert!(
            says.contains("another computer")
                && says.contains(&origin)
                && !says.contains("@remote"),
            "{says}"
        );
        assert!(try_start(&case, &id, Some(keys(&first)))["run"].is_string());
        let done = case.finish();
        assert_eq!(done["outcome"], "done", "{done:#}");
        assert_eq!((asked(&remote), asked(&case.fake)), (1, 0));
        let record = case.svc.record(&id, done["run"].as_str().unwrap()).unwrap();
        assert_eq!(record["requests"][0]["remote"], true);
        // The same model on a third computer is something new.
        let third = ollama();
        let (elsewhere, model) = case.use_remote(kind, &third);
        let mut boxes = boxes;
        boxes[0]["settings"]["model"] = json!(model);
        case.change(&id, &boxes, &["m.text>out.value"]);
        assert!(try_start(&case, &id, None)["review"].is_object());
        assert_eq!(asked(&third), 0);
        // An export does not carry the address.
        case.dialog.next(case.mine.0.join("out.json"));
        case.svc.export(&id).unwrap();
        let file = fs::read_to_string(case.mine.0.join("out.json")).unwrap();
        assert!(!file.contains(&elsewhere) && !file.contains("@remote"));
    });
}

/// The default model may be on another computer, so an empty model setting is no way round it.
#[test]
fn a_remote_default_model_is_checked_the_same() {
    both_kinds(|kind| {
        let case = case();
        let remote = ollama();
        let (_, model) = case.use_remote(kind, &remote);
        case.settings
            .update(|s| s.set("model", json!(model)))
            .unwrap();
        let file = case.pick(PickKind::File, case.write("a.txt", "private"));
        let id = case.add(
            &[
                node("f", "file", json!({ "file": file })),
                node("m", "summarise", json!({})),
                out(),
            ],
            &["f.text>m.text", "m.text>out.value"],
        );
        assert!(case.problems(&id)[0].contains("another computer"));
        assert_eq!(asked(&remote), 0);
    });
}

/// My own server on this PC is this PC: files may go to it, in its own API's words.
#[test]
fn my_server_on_this_pc_gets_files_and_answers_in_fields() {
    let case = case();
    let server = FakeOllama::start(|req, s| {
        if req.path == "/api/chat" {
            says(s, r#"{"name":"Ada"}"#);
        } else {
            basics(&req.path, &req.body, s);
        }
    });
    let first = crate::test_support::connect_own_server(&case.settings, &server);
    let model = first.replace("nomic-embed-text:latest", "small:1b");
    let file = case.pick(PickKind::File, case.write("a.txt", "private"));
    let id = case.add(
        &[
            node("f", "file", json!({ "file": file })),
            node(
                "m",
                "fields",
                json!({ "model": model, "fields": "name: text" }),
            ),
            out(),
        ],
        &["f.text>m.text", "m.data>out.value"],
    );
    let first = try_start(&case, &id, None);
    let says = first["review"]["abilities"].to_string();
    assert!(
        says.contains("small:1b on your own server on this PC"),
        "{says}"
    );
    assert!(try_start(&case, &id, Some(keys(&first)))["run"].is_string());
    let done = case.finish();
    assert_eq!(done["outcome"], "done", "{done:#}");
    assert_eq!((asked(&server), asked(&case.fake)), (1, 0));
    let record = case.svc.record(&id, done["run"].as_str().unwrap()).unwrap();
    let sent = &record["requests"][0];
    assert_eq!(
        (&sent["remote"], &sent["server"]),
        (&json!(false), &json!(true))
    );
    let body = &sent["body"];
    assert_eq!(body["response_format"]["type"], "json_schema");
    assert!(body.get("format").is_none() && body.get("tools").is_none());
    // The address is this PC's own business: an export names no such model.
    case.dialog.next(case.mine.0.join("out.json"));
    case.svc.export(&id).unwrap();
    let file = fs::read_to_string(case.mine.0.join("out.json")).unwrap();
    assert!(!file.contains("@server"), "{file}");
}

/// A follow-up in the quick ask box is sent with what its chat holds, so no workflow adds to one.
#[test]
fn a_workflow_does_not_add_to_a_quick_asks_chat() {
    let case = case();
    let (send, done) = std::sync::mpsc::channel();
    let sink = Box::new(move |e: Value| drop(send.send(e)));
    let start = case
        .chat
        .quick_ask("Hello", "small:1b", "2026-12-24", None, sink)
        .unwrap();
    while done.recv_timeout(Duration::from_secs(10)).unwrap()["type"] != "saved" {}
    let quick = start["chat"]["id"].as_str().unwrap();
    let id = case.add(
        &[text("a", "x"), node("c", "chat", json!({ "chat": quick }))],
        &["a.text>c.text"],
    );
    let problems = case.problems(&id);
    assert_eq!(problems.len(), 1);
    assert!(problems[0].starts_with("c: A workflow can’t add to a Quick asks chat"));
    // Nor when it is asked directly.
    assert!(
        case.chat
            .add_from_workflow(Some(quick), "Test", "x")
            .is_err()
    );
    let chat = case.chat.store().get(quick).unwrap().unwrap();
    assert_eq!(chat.messages().len(), 2);
}

/// The quick ask box may call nothing of Workflows.
#[test]
fn the_quick_ask_box_can_not_reach_workflows() {
    let caps = include_str!("../../../capabilities/quick-ask.json");
    assert!(caps.contains("allow-quick-ask-send") && !caps.contains("workflow"));
}

/// Notes are for chats. A workflow sends what its boxes say and nothing more.
#[test]
fn saved_notes_are_not_sent_with_a_workflow() {
    let case = case();
    case.settings
        .update(|s| {
            s.set(
                "memory",
                json!({ "about": true, "project": true, "propose": true }),
            )
        })
        .unwrap();
    let about = crate::memory::Scope::about();
    let source = crate::memory::store::Source::default();
    case.chat
        .memory()
        .add(&about, "Owls", "I keep 4217 owls.", true, source)
        .unwrap();
    let boxes = [
        node(
            "m",
            "ask",
            json!({ "prompt": "How many owls?", "system": "Be brief." }),
        ),
        out(),
    ];
    let id = case.add(&boxes, &["m.text>out.value"]);
    case.run_fine(&id);
    let body = &case.fake.chat_bodies()[0];
    assert_eq!(
        body["messages"],
        json!([
            { "role": "system", "content": "Be brief." },
            { "role": "user", "content": "How many owls?" },
        ])
    );
    assert!(body.get("tools").is_none());
    // The same question in a chat does get the note.
    let (send, done) = std::sync::mpsc::channel();
    let sink = Box::new(move |e: Value| drop(send.send(e)));
    case.chat
        .send(None, "How many owls?", "small:1b", sink)
        .unwrap();
    while done.recv_timeout(Duration::from_secs(10)).unwrap()["type"] != "saved" {}
    assert!(case.fake.chat_bodies()[1].to_string().contains("4217 owls"));
}
