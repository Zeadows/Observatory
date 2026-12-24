//! Types, circles, order, loops, and the sockets the page draws the same way.

use super::super::catalogue::{self, BOXES, CATEGORIES, Kind, Settings, fields, slots};
use super::super::graph::Plan;
use super::super::model::Node;
use super::super::value::{Val, as_text, coerce, part, refused};
use super::*;
use std::collections::HashSet;

fn word(id: &str) -> Value {
    text(id, id)
}

fn show(id: &str) -> Value {
    node(id, "show", json!({}))
}

fn fill(id: &str, template: &str) -> Value {
    node(id, "template", json!({ "text": template }))
}

/// The order of a plan as ids, with a loop's body in brackets.
fn order(boxes: &[Value], wires: &[&str]) -> String {
    fn write(plan: &Plan, list: &[usize]) -> String {
        list.iter()
            .map(|i| {
                let id = &plan.nodes[*i].node.id;
                plan.bodies
                    .get(i)
                    .map_or_else(|| id.clone(), |body| format!("{id}[{}]", write(plan, body)))
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
    let plan = Plan::build(&flow(boxes, wires), None).unwrap();
    write(&plan, &plan.order)
}

fn problems(boxes: &[Value], wires: &[&str]) -> Vec<String> {
    Plan::build(&flow(boxes, wires), None)
        .unwrap_err()
        .into_iter()
        .map(|p| format!("{}: {}", p.node.unwrap_or_default(), p.message))
        .collect()
}

fn parsed(v: Value) -> Node {
    serde_json::from_value(v).unwrap()
}

#[test]
fn the_catalogue_is_consistent() {
    let mut ids = HashSet::new();
    for b in BOXES {
        assert!(ids.insert(b.id), "{} is there twice", b.id);
        assert!(CATEGORIES.contains(&b.category), "{}", b.id);
        assert!(!b.title.is_empty() && !b.help.is_empty(), "{}", b.id);
        let mut settings = HashSet::new();
        for s in b.settings {
            assert!(settings.insert(s.id), "{}.{} is there twice", b.id, s.id);
            assert!(!s.label.is_empty());
        }
        for list in [b.inputs, b.outputs] {
            let ids: HashSet<&str> = list.iter().map(|s| s.id).collect();
            assert_eq!(ids.len(), list.len(), "{}", b.id);
        }
        // The defaults are values the setting takes, so a new box is never "changed".
        let fresh = parsed(node("n", b.id, json!({})));
        let given = Settings::of(&fresh).to_json();
        let again = parsed(node("n", b.id, given.clone()));
        assert_eq!(Settings::of(&again).to_json(), given, "{}", b.id);
        assert!(catalogue::sockets(&fresh).is_some());
    }
}

#[test]
fn a_setting_that_can_not_be_right_counts_as_its_default() {
    let of = |kind: &str, settings: Value| Settings::of(&parsed(node("n", kind, settings)));
    let s = of(
        "loop",
        json!({ "most": 5000, "failed": "explode", "extra": 1 }),
    );
    assert_eq!((s.count("most"), s.text("failed")), (1000, "stop"));
    assert_eq!(s.to_json().get("extra"), None);
    assert_eq!(of("loop", json!({ "most": "many" })).count("most"), 20);
    // A path is never taken from a workflow file, only the id of a choice.
    let s = of("file", json!({ "file": "C:\\Windows\\win.ini" }));
    assert_eq!(s.pick("file"), None);
}

/// The page works its sockets out itself, for speed. Both are tested with this file.
#[test]
fn sockets_match_the_page() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../ui/tests/fixtures/workflow-sockets.json"
    ))
    .unwrap();
    for case in &cases {
        let got = json!(catalogue::sockets(&parsed(case["box"].clone())));
        assert_eq!(got, case["sockets"], "{}", case["box"]);
    }
    let covered: HashSet<&str> = cases
        .iter()
        .filter_map(|c| c["box"]["type"].as_str())
        .collect();
    for b in BOXES {
        assert!(covered.contains(b.id), "{} has no case", b.id);
    }
}

/// The page's tests and its preview work with this copy of the catalogue. After changing a box,
/// run this test with `WRITE_FIXTURES=1` to write it again.
#[test]
fn the_pages_copy_of_the_catalogue_is_right() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ui/tests/fixtures/workflow-catalogue.json");
    let now = catalogue::to_json();
    if std::env::var_os("WRITE_FIXTURES").is_some() {
        let text = serde_json::to_string_pretty(&now).unwrap() + "\n";
        std::fs::write(&path, text).unwrap();
    }
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(kept, now);
}

#[test]
fn slots_are_only_proper_names() {
    let names = |t: &str| -> Vec<String> {
        slots(t)
            .iter()
            .map(|s| format!("{}|{}", s.name, s.path))
            .collect()
    };
    assert_eq!(names("Hi {{ name }} and {{a.b.0}}"), ["name|", "a|b.0"]);
    assert_eq!(names("{{{name}}}"), ["name|"]);
    assert_eq!(names("{{größe}} {{first name}}"), ["größe|", "first name|"]);
    for none in ["{{}}", "{{1a}}", "{{a", "{ {a}}", "{{a/b}}", "{{a.}}"] {
        assert_eq!(names(none), Vec::<String>::new(), "{none}");
    }
}

#[test]
fn fields_come_from_lines_or_a_schema() {
    let (list, schema) = fields("title: text\n\n count : number\nplain").unwrap();
    assert_eq!(
        list,
        [
            ("title".to_owned(), Kind::Text),
            ("count".to_owned(), Kind::Number),
            ("plain".to_owned(), Kind::Text)
        ]
    );
    assert_eq!(schema["required"], json!(["title", "count", "plain"]));
    assert_eq!(schema["properties"]["count"]["type"], "number");
    let own = r#"{"type":"object","properties":{"when":{"type":"string"},"n":{}}}"#;
    let (list, schema) = fields(own).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(schema, serde_json::from_str::<Value>(own).unwrap());
    for bad in [
        "",
        "a: text\na: text",
        "a: colour",
        "{\"type\":\"object\"}",
        "{ broken",
    ] {
        assert!(fields(bad).is_err(), "{bad}");
    }
}

#[test]
fn kinds_fit_and_values_change_only_where_nothing_is_lost() {
    assert!(Kind::Number.fits(Kind::Text));
    assert!(Kind::Any.fits(Kind::Number));
    assert!(Kind::List.fits(Kind::Data));
    assert!(!Kind::Text.fits(Kind::Number));
    assert!(!Kind::Data.fits(Kind::List));
    assert_eq!(coerce(json!(3.0), Kind::Text).unwrap(), "3");
    assert_eq!(as_text(&json!(["a", 1, true])), "a\n1\nyes");
    assert!(coerce(json!("3"), Kind::Number).is_err());
    let v = json!({ "items": [{ "title": "x" }] });
    assert_eq!(part(&v, "items[0].title"), Some(&json!("x")));
    assert_eq!(part(&v, "items.1.title"), None);
}

#[test]
fn a_value_remembers_where_it_came_from() {
    let typed = Val::typed("a");
    let file = Val::private("b");
    let both = Val::from("ab", [&typed, &file]);
    assert!(!both.typed && both.private);
    assert!(Val::from("a", [&typed]).typed);
    assert!(!Val::from("a", [&typed]).written().typed);
}

#[test]
fn values_that_are_too_deep_or_too_big_go_nowhere() {
    let mut v = json!(1);
    for _ in 0..100 {
        v = json!([v]);
    }
    assert_eq!(refused(&v), None);
    assert!(refused(&json!([v])).unwrap().contains("nested"));
    let long = json!("x".repeat(9 * 1024 * 1024));
    assert!(refused(&long).unwrap().contains("8 MB"));
}

#[test]
fn boxes_run_in_the_order_of_their_wires_and_only_when_needed() {
    let boxes = [
        show("out"),
        fill("both", "{{a}}{{b}}"),
        word("b"),
        word("a"),
        word("unused"),
    ];
    let wires = [
        "a.text>both.slot.a",
        "b.text>both.slot.b",
        "both.text>out.value",
    ];
    // `b` stands further left, so it goes before `a`.
    assert_eq!(order(&boxes, &wires), "b a both out");
}

#[test]
fn run_from_here_takes_what_follows_and_what_that_needs() {
    let w = flow(
        &[
            word("a"),
            fill("t", "{{x}}{{y}}"),
            show("one"),
            word("b"),
            show("two"),
        ],
        &[
            "a.text>t.slot.x",
            "b.text>t.slot.y",
            "t.text>one.value",
            "b.text>two.value",
        ],
    );
    let plan = Plan::build(&w, Some("t")).unwrap();
    let ids: Vec<&str> = plan.nodes.iter().map(|n| n.node.id.as_str()).collect();
    assert_eq!(ids, ["a", "t", "one", "b"]);
    let mut forced: Vec<&str> = plan
        .forced
        .iter()
        .map(|i| plan.nodes[*i].node.id.as_str())
        .collect();
    forced.sort_unstable();
    assert_eq!(forced, ["one", "t"]);
    // A box with nothing after it can still be run by itself.
    let plan = Plan::build(&flow(&[word("a")], &[]), Some("a")).unwrap();
    assert_eq!(plan.nodes.len(), 1);
    assert!(Plan::build(&w, Some("gone")).is_err());
}

#[test]
fn what_is_wrong_is_said_at_the_box() {
    assert!(problems(&[word("a")], &[])[0].contains("nothing to run yet"));
    let got = problems(
        &[word("a"), node("w", "loop", json!({})), show("out")],
        &["a.text>w.list", "w.item>out.value"],
    );
    assert_eq!(
        got,
        ["w: “List” takes list, but the wire from “Text” carries text."]
    );
    assert_eq!(
        problems(&[show("out")], &[]),
        ["out: “Value” needs a wire."]
    );
    // A slot that was renamed, and a box from somewhere else.
    let got = problems(
        &[word("a"), fill("t", "{{new}}"), show("out")],
        &["a.text>t.slot.old", "t.text>out.value"],
    );
    assert_eq!(got.len(), 2, "{got:?}");
    let got = problems(
        &[node("odd", "launch-missiles", json!({})), show("out")],
        &["odd.x>out.value"],
    );
    assert!(got[0].contains("not available in this version"));
}

#[test]
fn circles_are_refused_and_named() {
    let t = |id: &str| fill(id, "{{x}}");
    let got = problems(
        &[t("a"), t("b"), t("c"), show("out")],
        &[
            "a.text>b.slot.x",
            "b.text>c.slot.x",
            "c.text>a.slot.x",
            "c.text>out.value",
        ],
    );
    assert_eq!(got.len(), 3);
    assert!(got[0].contains("go round in a circle"));
    assert!(got.iter().all(|p| !p.starts_with("out")));
    // A box wired into itself, and a circle through a loop's list.
    let got = problems(
        &[t("a"), show("out")],
        &["a.text>a.slot.x", "a.text>out.value"],
    );
    assert_eq!(got.len(), 1);
    let got = problems(
        &[node("l", "loop", json!({})), show("out")],
        &["l.results>l.list", "l.results>out.value"],
    );
    assert!(got[0].contains("circle"), "{got:?}");
}

const LOOPED: &[&str] = &[
    "a.text>s.text",
    "s.list>l.list",
    "l.item>t.slot.x",
    "t.text>l.result",
    "l.results>out.value",
];

fn looped() -> Vec<Value> {
    vec![
        word("a"),
        node("s", "split", json!({})),
        node("l", "loop", json!({})),
        fill("t", "<{{x}}>"),
        show("out"),
    ]
}

#[test]
fn a_loop_holds_what_uses_its_item() {
    assert_eq!(order(&looped(), LOOPED), "a s l[t] out");
    // What it needs from outside runs before the loop, not in it.
    let mut boxes = looped();
    boxes[3] = fill("t", "{{x}}{{y}}");
    boxes.push(word("far"));
    let mut wires = LOOPED.to_vec();
    wires.push("far.text>t.slot.y");
    assert_eq!(order(&boxes, &wires), "a s far l[t] out");
}

#[test]
fn loops_nest() {
    let boxes = [
        word("a"),
        node("s", "split", json!({ "at": "paragraphs" })),
        node("l", "loop", json!({})),
        node("s2", "split", json!({})),
        node("l2", "loop", json!({})),
        fill("t", "{{x}}{{n}}"),
        node("j", "join", json!({})),
        show("out"),
    ];
    let wires = [
        "a.text>s.text",
        "s.list>l.list",
        "l.item>s2.text",
        "s2.list>l2.list",
        "l2.item>t.slot.x",
        "l.number>t.slot.n",
        "t.text>l2.result",
        "l2.results>j.list",
        "j.text>l.result",
        "l.results>out.value",
    ];
    assert_eq!(order(&boxes, &wires), "a s l[s2 l2[t] j] out");
}

#[test]
fn loops_that_make_no_sense_are_refused() {
    // Results without a Result.
    let got = problems(
        &looped(),
        &["a.text>s.text", "s.list>l.list", "l.results>out.value"],
    );
    assert!(got[0].contains("back into Result"), "{got:?}");
    // A result from outside.
    let mut boxes = looped();
    boxes.push(word("far"));
    let got = problems(
        &boxes,
        &[
            "a.text>s.text",
            "s.list>l.list",
            "far.text>l.result",
            "l.results>out.value",
        ],
    );
    assert!(got[0].contains("inside the loop"), "{got:?}");
    // One box that wants both an item and the finished list.
    let mut boxes = looped();
    boxes[4] = fill("out", "{{x}}{{y}}");
    boxes.push(show("end"));
    let mut wires = LOOPED[..4].to_vec();
    wires.extend([
        "l.results>out.slot.x",
        "l.item>out.slot.y",
        "out.text>end.value",
    ]);
    let got = problems(&boxes, &wires);
    assert!(got[0].contains("both one item and the finished list"));
    // One box in two loops side by side.
    let boxes = [
        word("a"),
        node("s", "split", json!({})),
        node("l", "loop", json!({})),
        node("m", "loop", json!({})),
        fill("t", "{{x}}{{y}}"),
        show("out"),
    ];
    let got = problems(
        &boxes,
        &[
            "a.text>s.text",
            "s.list>l.list",
            "s.list>m.list",
            "l.item>t.slot.x",
            "m.item>t.slot.y",
            "t.text>out.value",
        ],
    );
    assert!(got[0].contains("two loops"), "{got:?}");
}

/// The biggest document that is taken is planned without a wait anyone would notice.
#[test]
fn two_thousand_boxes_are_planned_quickly() {
    let mut boxes = vec![word("b0")];
    let mut wires = Vec::new();
    for i in 1..1_999 {
        boxes.push(fill(&format!("b{i}"), "{{x}}"));
        wires.push(format!("b{}.text>b{i}.slot.x", i - 1));
    }
    boxes.push(show("out"));
    wires.push("b1998.text>out.value".to_owned());
    let wires: Vec<&str> = wires.iter().map(String::as_str).collect();
    let w = flow(&boxes, &wires);
    let began = Instant::now();
    let plan = Plan::build(&w, None).unwrap();
    assert_eq!(plan.order.len(), 2_000);
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
}

/// Looking for the end of a slot stops where no slot can be that long.
#[test]
fn a_text_full_of_brackets_is_read_at_once() {
    use super::super::catalogue::slots;
    let began = Instant::now();
    for text in ["{{a", "{{", "{{é "].map(|s| s.repeat(200_000 / s.len())) {
        assert!(slots(&format!("{text}{}}}}}", " ".repeat(200))).is_empty());
    }
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );
    // The same limit as on the page: 130 characters between the brackets.
    let padded = |n: usize| format!("{{{{{}a}}}}", "\u{2003}".repeat(n));
    assert_eq!(slots(&padded(129)).len(), 1);
    assert_eq!(slots(&padded(130)).len(), 0);
}
