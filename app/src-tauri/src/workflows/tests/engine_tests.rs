//! Whole runs: branches, loops, what is remembered, stopping, game mode, and what the page sees.

use super::*;
use crate::game_mode::Status;
use crate::test_support::{chunk_line, stream_head};
use std::collections::HashMap;

fn ask(id: &str, prompt: &str) -> Value {
    node(id, "ask", json!({ "prompt": prompt }))
}

fn lines(id: &str, text_: &str) -> Vec<Value> {
    vec![text(id, text_), node("list", "split", json!({}))]
}

/// Streams a few words and then nothing, like a model that is slow.
fn stalling() -> FakeOllama {
    FakeOllama::start(|req, s| {
        if req.path != "/api/chat" {
            return basics(&req.path, &req.body, s);
        }
        stream_head(s);
        let _ = chunk_line(
            s,
            json!({"message": {"role": "assistant", "content": "Some words"}}),
        );
        std::thread::sleep(Duration::from_secs(8));
    })
}

#[test]
fn a_run_ends_with_every_state_told_in_order() {
    let case = case();
    let id = case.add(
        &[text("a", "Hello"), ask("m", "Say {{x}}"), out()],
        &["a.text>m.slot.x", "m.text>out.value"],
    );
    let done = case.run_fine(&id);
    assert_eq!(shown(&done, "out"), "Answer 1.");
    for b in ["a", "m", "out"] {
        assert_eq!(state(&done, b), "done");
    }
    assert_eq!(done["boxes"]["a"]["outputs"]["text"]["text"], "Hello");
    assert_eq!(done["boxes"]["m"]["text"], "Answer 1.");
    let events = case.events.lock().unwrap();
    assert_eq!(events[0]["type"], "start");
    assert_eq!(events.last().unwrap()["type"], "done");
    for (n, e) in events.iter().enumerate() {
        assert_eq!(e["seq"], json!(n + 1), "no event is lost or overtaken");
        assert_eq!(e["workflow"], json!(id));
    }
    assert_eq!(done["seq"], json!(events.len()));
    // The text streamed before the box was done.
    let at = |f: &dyn Fn(&Value) -> bool| events.iter().position(f).unwrap();
    assert!(at(&|e| e["type"] == "text") < at(&|e| e["box"] == "m" && e["state"] == "done"));
}

#[test]
fn the_way_not_taken_is_skipped_and_merge_brings_them_back() {
    let case = case();
    let boxes = [
        node("n", "number", json!({ "number": 7 })),
        node("if", "if", json!({ "test": "more", "than": "5" })),
        node("big", "template", json!({ "text": "big {{x}}" })),
        node("small", "template", json!({ "text": "small {{x}}" })),
        node("m", "merge", json!({})),
        out(),
    ];
    let wires = [
        "n.number>if.value",
        "if.yes>big.slot.x",
        "if.no>small.slot.x",
        "big.text>m.in.1",
        "small.text>m.in.2",
        "m.value>out.value",
    ];
    let id = case.add(&boxes, &wires);
    let done = case.run_fine(&id);
    assert_eq!(shown(&done, "out"), "big 7");
    assert_eq!(state(&done, "small"), "skipped");
    // Without the merge, the end of the way not taken is skipped too, and the run is fine.
    let id = case.add(
        &[boxes[0].clone(), boxes[1].clone(), out()],
        &["n.number>if.value", "if.no>out.value"],
    );
    let done = case.run_fine(&id);
    assert_eq!(state(&done, "out"), "skipped");
}

#[test]
fn a_loop_runs_its_body_once_for_each_item() {
    let case = case();
    let mut boxes = lines("a", "one\ntwo\n\nthree");
    boxes.extend([
        node("l", "loop", json!({})),
        node("t", "template", json!({ "text": "{{n}}:{{x}}" })),
        node("j", "join", json!({ "mark": ", " })),
        out(),
    ]);
    let wires = [
        "a.text>list.text",
        "list.list>l.list",
        "l.item>t.slot.x",
        "l.number>t.slot.n",
        "t.text>l.result",
        "l.results>j.list",
        "j.text>out.value",
    ];
    let id = case.add(&boxes, &wires);
    let done = case.run_fine(&id);
    assert_eq!(shown(&done, "out"), "1:one, 2:two, 3:three");
    assert_eq!(
        done["boxes"]["l"]["progress"],
        json!({ "done": 3, "of": 3 })
    );
    // Its limit holds, and the log says what was left out.
    boxes[2] = node("l", "loop", json!({ "most": 2 }));
    case.change(&id, &boxes, &wires);
    let done = case.run_fine(&id);
    assert_eq!(shown(&done, "out"), "1:one, 2:two");
    assert!(log(&done).contains("1 were left out"), "{}", log(&done));
    // An empty list goes round no times.
    boxes[0] = text("a", "  ");
    case.change(&id, &boxes, &wires);
    let done = case.run_fine(&id);
    assert_eq!(shown(&done, "out"), "");
    assert_eq!(state(&done, "t"), "skipped");
}

#[test]
fn a_failed_item_stops_the_run_or_is_left_out() {
    let case = case();
    let mut boxes = lines("a", "{\"n\":1}\nnot data\n{\"n\":3}");
    boxes.extend([
        node("l", "loop", json!({ "failed": "skip" })),
        node("g", "json-get", json!({ "path": "n" })),
        out(),
    ]);
    let wires = [
        "a.text>list.text",
        "list.list>l.list",
        "l.item>g.data",
        "g.value>l.result",
        "l.results>out.value",
    ];
    let id = case.add(&boxes, &wires);
    let done = case.run_fine(&id);
    assert_eq!(shown(&done, "out"), "1\n3");
    assert!(log(&done).contains("Number 2 was left out"));
    boxes[2] = node("l", "loop", json!({}));
    case.change(&id, &boxes, &wires);
    let done = case.run(&id);
    assert_eq!(done["outcome"], "failed");
    assert!(done["error"].as_str().unwrap().contains("not JSON"));
    assert_eq!(state(&done, "g"), "failed");
    assert_eq!(state(&done, "l"), "stopped");
    assert_eq!(state(&done, "out"), "waiting");
}

#[test]
fn only_what_changed_is_asked_again() {
    let case = case();
    let boxes = |b: &str| {
        [
            text("a", "same"),
            text("b", b),
            ask("one", "One {{x}}"),
            ask("two", "Two {{x}}"),
            node("t", "template", json!({ "text": "{{p}} {{q}}" })),
            out(),
        ]
    };
    let wires = [
        "a.text>one.slot.x",
        "b.text>two.slot.x",
        "one.text>t.slot.p",
        "two.text>t.slot.q",
        "t.text>out.value",
    ];
    let id = case.add(&boxes("first"), &wires);
    case.run_fine(&id);
    assert_eq!(asked(&case.fake), 2);
    let done = case.run_fine(&id);
    assert_eq!(asked(&case.fake), 2, "nothing changed");
    assert_eq!(state(&done, "one"), "reused");
    assert_eq!(done["boxes"]["one"]["note"], "last answer used again");
    assert_eq!(shown(&done, "out"), "Answer 1. Answer 2.");
    assert_eq!(done["boxes"]["one"]["text"], "Answer 1.");
    case.change(&id, &boxes("second"), &wires);
    let done = case.run_fine(&id);
    assert_eq!(asked(&case.fake), 3);
    assert_eq!(state(&done, "one"), "reused");
    assert_eq!(state(&done, "two"), "done");
    // Run from here asks again, but only from there.
    case.go(Start {
        id: id.clone(),
        from: Some("two".to_owned()),
        ..Start::default()
    });
    case.finish();
    assert_eq!(asked(&case.fake), 4);
    // Another answer is another input: a changed model setting asks again.
    case.settings
        .update(|s| s.set("systemPrompt", json!("Be brief.")))
        .unwrap();
    let mut other = boxes("second");
    other[2]["settings"]["temperature"] = json!(0.1);
    case.change(&id, &other, &wires);
    case.run_fine(&id);
    assert_eq!(asked(&case.fake), 5);
    // "Ask again every run".
    other[2]["settings"]["fresh"] = json!(true);
    case.change(&id, &other, &wires);
    case.run_fine(&id);
    case.run_fine(&id);
    assert_eq!(asked(&case.fake), 7);
}

#[test]
fn a_stopped_run_keeps_what_it_had_and_frees_the_place() {
    let case = with(stalling());
    let id = case.add(&[ask("m", "Go"), out()], &["m.text>out.value"]);
    case.start(&id);
    case.until("streamed text", |s| s["boxes"]["m"]["text"] == "Some words");
    // One run at a time, and a running workflow is not deleted.
    let again = case.svc.start(Start {
        id: id.clone(),
        ..Start::default()
    });
    assert!(again.unwrap_err().contains("running already"));
    assert!(case.svc.delete(&id).is_err());
    assert!(case.svc.delete_all().is_err());
    let began = Instant::now();
    assert_eq!(case.svc.stop_and_wait(Duration::from_secs(5)), (true, true));
    assert!(began.elapsed() < Duration::from_secs(3));
    let done = case.svc.status();
    assert_eq!(done["outcome"], "stopped");
    assert_eq!(state(&done, "m"), "stopped");
    assert_eq!(state(&done, "out"), "waiting");
    // What was sent and what had come back is on disk.
    let run = done["run"].as_str().unwrap();
    let kept = case.svc.store().run(&id, run).unwrap();
    assert_eq!(kept["requests"][0]["reply"], "Some words");
    assert_eq!(kept["requests"][0]["stopped"], true);
    assert!(!case.svc.stop());
    case.svc.delete(&id).unwrap();
}

#[test]
fn a_question_waits_for_me_and_stop_ends_it() {
    let case = case();
    let boxes = [
        text("a", "Draft"),
        node("ok", "approve", json!({ "question": "Good?" })),
        node(
            "w",
            "ask-me",
            json!({ "question": "Better?", "edit": true }),
        ),
        out(),
        node("no", "show", json!({})),
    ];
    let wires = [
        "a.text>ok.value",
        "ok.yes>w.value",
        "w.text>out.value",
        "ok.no>no.value",
    ];
    let id = case.add(&boxes, &wires);
    case.start(&id);
    let q = case.question();
    assert_eq!(
        (q["question"].as_str(), q["value"].as_str()),
        (Some("Good?"), Some("Draft"))
    );
    assert_eq!(state(&case.svc.status(), "ok"), "asking");
    assert!(!case.svc.answer("another", true, "").unwrap());
    assert!(
        case.svc
            .answer(q["id"].as_str().unwrap(), true, "")
            .unwrap()
    );
    let q = case.until("the next one", |s| s["ask"]["question"] == "Better?")["ask"].clone();
    assert_eq!(q["edit"], true);
    assert!(
        case.svc
            .answer(q["id"].as_str().unwrap(), true, "Final")
            .unwrap()
    );
    let done = case.finish();
    assert_eq!(shown(&done, "out"), "Final");
    assert_eq!(state(&done, "no"), "skipped");
    // No, the other way round; the answer is asked for again each run.
    case.start(&id);
    let q = case.question();
    case.svc
        .answer(q["id"].as_str().unwrap(), false, "")
        .unwrap();
    assert_eq!(shown(&case.finish(), "no"), "Draft");
    case.start(&id);
    case.question();
    assert_eq!(case.svc.stop_and_wait(Duration::from_secs(5)), (true, true));
    assert_eq!(case.svc.status()["ask"], Value::Null);
}

#[test]
fn variables_ask_for_values_of_their_kind() {
    let case = case();
    let boxes = [
        node("t", "variable", json!({ "name": "Topic", "value": "Tea" })),
        node("n", "variable", json!({ "kind": "number", "value": "2" })),
        node("s", "template", json!({ "text": "{{t}}/{{n}}" })),
        out(),
    ];
    let wires = ["t.value>s.slot.t", "n.value>s.slot.n", "s.text>out.value"];
    let id = case.add(&boxes, &wires);
    assert_eq!(shown(&case.run_fine(&id), "out"), "Tea/2");
    let given = |t: Value, n: Value| Start {
        id: id.clone(),
        variables: HashMap::from([("t".to_owned(), t), ("n".to_owned(), n)]),
        ..Start::default()
    };
    case.go(given(json!("Milk"), json!("3,5")));
    assert_eq!(shown(&case.finish(), "out"), "Milk/3.5");
    case.go(given(json!("Milk"), json!("many")));
    assert!(
        case.finish()["error"]
            .as_str()
            .unwrap()
            .contains("needs a number")
    );
    assert!(case.svc.start(given(json!(["no"]), json!(1))).is_err());
}

#[test]
fn a_game_pauses_the_run_before_the_next_request() {
    let case = case();
    let id = case.add(&[ask("m", "Go"), out()], &["m.text>out.value"]);
    case.chat.game.set_test_status(Status::Active);
    case.start(&id);
    case.until("the pause", |s| s["paused"] == true);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(asked(&case.fake), 0);
    case.chat.game.set_test_status(Status::Ready);
    let done = case.finish();
    assert_eq!(done["outcome"], "done");
    assert_eq!(done["paused"], false);
    // Stop works while it is paused.
    case.chat.game.set_test_status(Status::Active);
    case.go(Start {
        id,
        from: Some("m".to_owned()),
        ..Start::default()
    });
    case.until("the pause", |s| s["paused"] == true);
    assert_eq!(case.svc.stop_and_wait(Duration::from_secs(5)), (true, true));
    assert_eq!(asked(&case.fake), 1);
}

/// Every request is on record from the box that made it, with its exact body, and the record
/// outlives the run.
#[test]
fn what_was_sent_is_the_request_that_was_sent() {
    let case = case();
    let id = case.add(
        &[ask("m", "One"), ask("k", "Two {{x}}"), out()],
        &["m.text>k.slot.x", "k.text>out.value"],
    );
    let done = case.run_fine(&id);
    assert_eq!(done["boxes"]["m"]["requests"], 1);
    assert!(done.get("requests").is_none(), "a snapshot stays small");
    let run = done["run"].as_str().unwrap();
    let from_memory = case.svc.record(&id, run).unwrap();
    let from_disk = case.svc.store().run(&id, run).unwrap();
    for record in [from_memory, from_disk] {
        let requests = record["requests"].as_array().unwrap();
        let bodies = case.fake.chat_bodies();
        assert_eq!(requests.len(), 2);
        for (r, body) in requests.iter().zip(&bodies) {
            assert_eq!(r["body"], *body);
            assert_eq!(r["remote"], false);
        }
        assert_eq!(requests[1]["box"], "k");
        assert_eq!(requests[1]["reply"], "Answer 2.");
    }
    let listed = case.svc.get(&id).unwrap()["runs"].clone();
    assert_eq!(listed[0]["requests"], 2);
    assert_eq!(listed[0]["outcome"], "done");
}

#[test]
fn a_model_that_fails_ends_the_run_with_its_reason() {
    let case = with(FakeOllama::start(|req, s| {
        if req.path == "/api/chat" {
            json_reply(s, 500, &json!({"error": "out of memory"}));
        } else {
            basics(&req.path, &req.body, s);
        }
    }));
    let id = case.add(&[ask("m", "Go"), out()], &["m.text>out.value"]);
    let done = case.run(&id);
    assert_eq!(done["outcome"], "failed");
    assert_eq!(state(&done, "m"), "failed");
    assert!(
        done["boxes"]["m"]["error"]
            .as_str()
            .unwrap()
            .contains("out of memory"),
        "{done:#}"
    );
    let record = case.svc.record(&id, done["run"].as_str().unwrap()).unwrap();
    assert!(record["requests"][0]["error"].is_string());
}

/// Nothing runs, and nothing is read or asked, until I press Run.
#[test]
fn opening_listing_and_importing_run_nothing() {
    let case = case();
    let id = case.add(&[ask("m", "Go"), out()], &["m.text>out.value"]);
    case.svc.list().unwrap();
    case.svc.get(&id).unwrap();
    case.svc
        .import_text(&doc(&[ask("m", "Go"), out()], &["m.text>out.value"]).to_string())
        .unwrap();
    assert!(!case.svc.is_busy());
    assert_eq!(case.svc.status(), Value::Null);
    assert!(case.fake.requests.lock().unwrap().is_empty());
}

/// A model that was pulled again under its old name is another model.
#[test]
fn an_answer_is_not_used_again_for_a_changed_model() {
    let digest = Arc::new(Mutex::new("one"));
    let now = Arc::clone(&digest);
    let case = with(FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/chat" => says(s, "Hi."),
        "/api/tags" => {
            let digest = *now.lock().unwrap();
            json_reply(
                s,
                200,
                &json!({"models": [{"name": "small:1b", "digest": digest}]}),
            );
        }
        _ => basics(&req.path, &req.body, s),
    }));
    let id = case.add(
        &[node("m", "ask", json!({ "prompt": "Hello" })), out()],
        &["m.text>out.value"],
    );
    case.run_fine(&id);
    assert_eq!(state(&case.run_fine(&id), "m"), "reused");
    *digest.lock().unwrap() = "two";
    assert_eq!(state(&case.run_fine(&id), "m"), "done");
    assert_eq!(asked(&case.fake), 2);
}
