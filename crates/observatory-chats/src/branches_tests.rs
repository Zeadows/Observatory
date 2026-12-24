//! Versions of messages (S6a): fork, switch, versions, and the LOCAL v1 round trip.

use crate::json::JsonValue;
use crate::local_v1;
use crate::{BRANCHES, Chat, Message};

const ID: &str = "0123456789abcdef01234567";

fn msg(id: &str, role: &str, text: &str, at: &str) -> Message {
    let mut o = crate::json::JsonObject::new();
    o.insert("id", id);
    o.insert("role", role);
    o.insert("content", text);
    o.insert("createdAt", at);
    Message::from_object(o)
}

fn chat(messages: Vec<Message>) -> Chat {
    let mut c = Chat::parse(&format!(
        r#"{{"version":1,"id":"{ID}","title":"T","titleSetByUser":false,"model":"m","createdAt":"2026-01-01T00:00:00.000Z","updatedAt":"2026-01-01T00:00:00.000Z","messages":[]}}"#
    ))
    .unwrap();
    *c.messages_mut() = messages;
    c
}

fn ids(c: &Chat) -> Vec<&str> {
    c.messages().iter().map(Message::id).collect()
}

/// u1 a1 u2 a2, times in order.
fn base() -> Chat {
    chat(vec![
        msg("00000000000000u1", "user", "q1", "2026-01-01T00:00:01.000Z"),
        msg(
            "00000000000000a1",
            "assistant",
            "r1",
            "2026-01-01T00:00:02.000Z",
        ),
        msg("00000000000000u2", "user", "q2", "2026-01-01T00:00:03.000Z"),
        msg(
            "00000000000000a2",
            "assistant",
            "r2",
            "2026-01-01T00:00:04.000Z",
        ),
    ])
}

#[test]
fn a_chat_without_versions_has_no_key_and_is_byte_identical() {
    let c = base();
    let before = c.to_json_string();
    assert!(c.get(BRANCHES).is_none());
    assert!(c.versions().is_empty());
    assert_eq!(c.branch_count(), 0);
    let mut c2 = c.clone();
    c2.fork_at(4).unwrap(); // at the end: nothing moves
    assert_eq!(c2.to_json_string(), before);
}

#[test]
fn regenerating_keeps_the_old_reply_as_a_version() {
    let mut c = base();
    c.fork_at(3).unwrap();
    c.messages_mut().push(msg(
        "00000000000000b2",
        "assistant",
        "r2 again",
        "2026-01-01T00:00:05.000Z",
    ));
    assert_eq!(
        ids(&c),
        [
            "00000000000000u1",
            "00000000000000a1",
            "00000000000000u2",
            "00000000000000b2"
        ]
    );
    let v = c.versions();
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].message_id, "00000000000000b2");
    assert_eq!((v[0].index, v[0].count), (2, 2));
    assert_eq!(v[0].ids, ["00000000000000a2", "00000000000000b2"]);
    // Regenerating again: three versions, the newest shown.
    c.fork_at(3).unwrap();
    c.messages_mut().push(msg(
        "00000000000000c2",
        "assistant",
        "r2 third",
        "2026-01-01T00:00:06.000Z",
    ));
    let v = c.versions();
    assert_eq!((v[0].index, v[0].count), (3, 3));
    // Back to the first: the others are kept.
    c.switch_version("00000000000000a2").unwrap();
    assert_eq!(c.messages()[3].content(), "r2");
    let v = c.versions();
    assert_eq!((v[0].index, v[0].count), (1, 3));
    assert_eq!(c.branch_count(), 2);
}

#[test]
fn editing_an_earlier_question_keeps_the_whole_old_continuation() {
    let mut c = base();
    c.fork_at(0).unwrap();
    assert!(c.messages().is_empty());
    c.messages_mut().push(msg(
        "00000000000000v1",
        "user",
        "q1 edited",
        "2026-01-01T00:01:00.000Z",
    ));
    c.messages_mut().push(msg(
        "00000000000000w1",
        "assistant",
        "new answer",
        "2026-01-01T00:01:01.000Z",
    ));
    assert_eq!(c.branch_count(), 4);
    let v = c.versions();
    assert_eq!(v.len(), 1, "only the first message has versions");
    assert_eq!(v[0].message_id, "00000000000000v1");
    assert_eq!((v[0].index, v[0].count), (2, 2));
    // Switching back brings the old question and everything that followed it.
    c.switch_version("00000000000000u1").unwrap();
    assert_eq!(
        ids(&c),
        [
            "00000000000000u1",
            "00000000000000a1",
            "00000000000000u2",
            "00000000000000a2"
        ]
    );
    assert_eq!(
        c.branch_count(),
        2,
        "the edited version and its reply are kept"
    );
    // And forward again.
    c.switch_version("00000000000000v1").unwrap();
    assert_eq!(ids(&c), ["00000000000000v1", "00000000000000w1"]);
}

#[test]
fn a_switch_restores_the_continuation_that_was_shown_last() {
    // u1 a1 u2 a2; regenerate a2 -> b2; switch to a1's sibling? Build: edit u2 -> x2 (+ y2),
    // then switch u2 back: the old u2 comes back with a2 (its last-shown reply), not nothing.
    let mut c = base();
    c.fork_at(3).unwrap();
    c.messages_mut().push(msg(
        "00000000000000b2",
        "assistant",
        "r2b",
        "2026-01-01T00:00:05.000Z",
    ));
    // Show a2 again, then edit u2: the path u2,a2 becomes a version.
    c.switch_version("00000000000000a2").unwrap();
    c.fork_at(2).unwrap();
    c.messages_mut().push(msg(
        "00000000000000x2",
        "user",
        "q2 edited",
        "2026-01-01T00:00:07.000Z",
    ));
    c.switch_version("00000000000000u2").unwrap();
    assert_eq!(
        ids(&c),
        [
            "00000000000000u1",
            "00000000000000a1",
            "00000000000000u2",
            "00000000000000a2"
        ],
        "a2 was the reply shown last under u2"
    );
    let v = c.versions();
    let reply = v
        .iter()
        .find(|v| v.message_id == "00000000000000a2")
        .unwrap();
    assert_eq!((reply.index, reply.count), (1, 2));
    let question = v
        .iter()
        .find(|v| v.message_id == "00000000000000u2")
        .unwrap();
    assert_eq!((question.index, question.count), (1, 2));
}

#[test]
fn editing_within_a_branch_adds_a_third_version_and_keeps_both_older_ones() {
    let mut c = base();
    c.fork_at(2).unwrap();
    c.messages_mut().push(msg(
        "00000000000000x2",
        "user",
        "q2 v2",
        "2026-01-01T00:00:07.000Z",
    ));
    c.messages_mut().push(msg(
        "00000000000000y2",
        "assistant",
        "r",
        "2026-01-01T00:00:08.000Z",
    ));
    // Edit again inside the new branch.
    c.fork_at(2).unwrap();
    c.messages_mut().push(msg(
        "00000000000000z2",
        "user",
        "q2 v3",
        "2026-01-01T00:00:09.000Z",
    ));
    let v = c.versions();
    let q = v
        .iter()
        .find(|v| v.message_id == "00000000000000z2")
        .unwrap();
    assert_eq!((q.index, q.count), (3, 3));
    c.switch_version("00000000000000x2").unwrap();
    assert_eq!(c.messages()[3].id(), "00000000000000y2");
}

#[test]
fn switching_to_an_unknown_or_unreachable_version_changes_nothing() {
    let mut c = base();
    let before = c.to_json_string();
    assert!(c.switch_version("ffffffffffffffff").is_err());
    assert_eq!(c.to_json_string(), before);
    // A shown message: nothing to do.
    c.switch_version("00000000000000a2").unwrap();
    assert_eq!(c.to_json_string(), before);
    // A version whose parent is itself not shown is refused.
    c.fork_at(2).unwrap();
    c.messages_mut().push(msg(
        "00000000000000x2",
        "user",
        "x",
        "2026-01-01T00:00:09.000Z",
    ));
    let mid = c.to_json_string();
    assert!(
        c.switch_version("00000000000000a2").is_err(),
        "a2's parent u2 isn't shown"
    );
    assert_eq!(c.to_json_string(), mid);
}

#[test]
fn unreadable_branches_are_set_aside_untouched_and_do_not_lock_the_chat() {
    let mut c = base();
    c.set(BRANCHES, "something damaged by hand");
    assert!(c.versions().is_empty());
    assert!(c.hidden_after_end().is_none());
    assert_eq!(c.versions_notice(), Some(crate::VERSIONS_UNREADABLE));
    // Reading changes nothing; the next edit sets the value aside, then branches as usual.
    c.fork_at(3).unwrap();
    assert_eq!(
        c.get(crate::BRANCHES_DAMAGED).and_then(JsonValue::as_str),
        Some("something damaged by hand")
    );
    assert_eq!(c.branch_count(), 1);
    assert_eq!(c.versions_notice(), Some(crate::VERSIONS_SET_ASIDE));
    c.messages_mut().push(msg(
        "00000000000000b2",
        "assistant",
        "r2 again",
        "2026-01-01T00:00:05.000Z",
    ));
    assert_eq!(c.versions().len(), 1, "versions work again");
    // A second damaged value never overwrites the first.
    c.set(BRANCHES, JsonValue::parse("7").unwrap());
    c.fork_at(3).unwrap();
    assert_eq!(
        c.get(crate::BRANCHES_DAMAGED).and_then(JsonValue::as_str),
        Some("something damaged by hand")
    );
    assert_eq!(
        c.get("branchesDamaged2").and_then(JsonValue::as_u64),
        Some(7)
    );
    // It survives LOCAL v1 (an unknown key is kept).
    let round = Chat::parse(&c.to_json_string()).unwrap();
    assert!(round.get(crate::BRANCHES_DAMAGED).is_some());
}

#[test]
fn a_reply_kept_by_a_regenerate_that_never_finished_can_be_shown_again() {
    let mut c = base();
    // Regenerate moved a2 aside, then the app closed before a new reply was saved.
    c.fork_at(3).unwrap();
    assert_eq!(ids(&c).last(), Some(&"00000000000000u2"));
    assert!(c.versions().is_empty(), "no shown message has versions");
    let (after, hidden) = c.hidden_after_end().expect("the old reply is listed");
    assert_eq!(after.as_deref(), Some("00000000000000u2"));
    assert_eq!(hidden, ["00000000000000a2"]);
    // Showing it again puts it back where it was; nothing else changes.
    c.switch_version("00000000000000a2").unwrap();
    assert_eq!(ids(&base()), ids(&c));
    assert!(c.hidden_after_end().is_none());
    assert!(c.get(BRANCHES).is_none(), "the key goes when empty");
    // A finished regenerate is a normal version, not an end one.
    c.fork_at(3).unwrap();
    c.messages_mut().push(msg(
        "00000000000000b2",
        "assistant",
        "r2 again",
        "2026-01-01T00:00:05.000Z",
    ));
    assert!(c.hidden_after_end().is_none());
    assert_eq!(c.versions().len(), 1);
}

#[test]
fn damaged_entries_are_kept_and_ignored() {
    let mut c = base();
    c.set(
        BRANCHES,
        JsonValue::Array(vec![
            JsonValue::from("junk"),
            JsonValue::parse(r#"{"parent":7,"message":{"id":"x"}}"#).unwrap(),
        ]),
    );
    assert!(c.versions().is_empty());
    assert_eq!(c.branch_count(), 0);
    c.fork_at(3).unwrap();
    let Some(JsonValue::Array(list)) = c.get(BRANCHES) else {
        panic!()
    };
    assert_eq!(list.len(), 3, "the two odd entries stay");
    assert_eq!(c.branch_count(), 1);
}

#[test]
fn versions_survive_the_local_v1_round_trip_and_the_active_path_is_the_messages() {
    let mut c = base();
    c.fork_at(3).unwrap();
    c.messages_mut().push(msg(
        "00000000000000b2",
        "assistant",
        "r2b",
        "2026-01-01T00:00:05.000Z",
    ));
    let text = local_v1::encode_chat(&c);
    let back = local_v1::decode_chat(text.as_bytes()).unwrap();
    assert_eq!(back, c);
    assert_eq!(local_v1::encode_chat(&back), text, "byte for byte");
    // A LOCAL v1 reader sees the active path in `messages` and an extra key it ignores.
    let plain: serde_json::Value = serde_json::from_str(&text).unwrap();
    let shown: Vec<&str> = plain["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        shown,
        [
            "00000000000000u1",
            "00000000000000a1",
            "00000000000000u2",
            "00000000000000b2"
        ]
    );
    assert_eq!(plain["version"], 1);
    assert_eq!(plain[BRANCHES][0]["parent"], "00000000000000u2");
    assert_eq!(plain[BRANCHES][0]["message"]["content"], "r2");
    // Switching back and removing the version leaves no key behind.
    let mut c2 = back;
    c2.switch_version("00000000000000a2").unwrap();
    assert!(c2.get(BRANCHES).is_some());
}

#[test]
fn paths_through_versions_are_found() {
    let mut c = base();
    c.fork_at(2).unwrap();
    c.messages_mut().push(msg(
        "00000000000000x2",
        "user",
        "x",
        "2026-01-01T00:00:09.000Z",
    ));
    let eq = |a: &Message, b: &Message| a.fields() == b.fields();
    let old: Vec<Message> = base().messages().to_vec();
    assert!(
        c.has_path_starting_with(&old, eq),
        "the old path is a version"
    );
    assert!(c.has_path_starting_with(&old[..3], eq));
    assert!(c.has_path_starting_with(c.messages(), eq));
    let mut other = old.clone();
    other[3] = msg(
        "00000000000000q2",
        "assistant",
        "?",
        "2026-01-01T00:00:04.000Z",
    );
    assert!(!c.has_path_starting_with(&other, eq));
    assert!(c.has_path_starting_with(&[], eq));
}

#[test]
fn branch_messages_can_be_changed_in_place() {
    let mut c = base();
    c.fork_at(2).unwrap();
    c.map_branch_messages(|m| m.set("content", "changed"));
    assert!(c.branch_messages().iter().all(|m| m.content() == "changed"));
    assert_eq!(c.branch_messages().len(), 2);
}

// ---- S15: the branch tree, showing any branch, and branch lines -------------------------------

/// Shown: u1 a1 v2 b2. Hidden: u2 a2 (with a second reply a3 after u2) beside v2.
fn nested() -> Chat {
    let mut c = base();
    c.fork_at(3).unwrap();
    c.messages_mut().push(msg(
        "00000000000000a3",
        "assistant",
        "r2 again",
        "2026-01-01T00:00:05.000Z",
    ));
    c.fork_at(2).unwrap();
    c.messages_mut().push(msg(
        "00000000000000v2",
        "user",
        "q2 edited",
        "2026-01-01T00:00:06.000Z",
    ));
    c.messages_mut().push(msg(
        "00000000000000b2",
        "assistant",
        "r2 edited",
        "2026-01-01T00:00:07.000Z",
    ));
    c
}

fn tree(c: &Chat) -> Vec<String> {
    c.branch_tree()
        .iter()
        .map(|r| {
            let ids: Vec<&str> = r.ids.iter().map(|id| &id[14..]).collect();
            format!(
                "{}{} {}/{} {}",
                "-".repeat(r.depth),
                ids.join(" "),
                r.index,
                r.count,
                if r.shown { "shown" } else { "hidden" }
            )
        })
        .collect()
}

#[test]
fn the_tree_has_one_row_per_run_without_a_choice() {
    assert!(chat(Vec::new()).branch_tree().is_empty());
    assert_eq!(tree(&base()), ["u1 a1 u2 a2 1/1 shown"]);
    let c = nested();
    assert_eq!(
        tree(&c),
        [
            "u1 a1 1/1 shown",
            "-u2 1/2 hidden",
            "--a2 1/2 hidden",
            "--a3 2/2 hidden",
            "-v2 b2 2/2 shown",
        ]
    );
    let rows = c.branch_tree();
    assert_eq!(
        rows.iter().map(|r| r.parent).collect::<Vec<_>>(),
        [None, Some(0), Some(1), Some(1), Some(0)]
    );
    // A reply hidden with nothing shown in its place is its own row.
    let mut c = base();
    c.fork_at(3).unwrap();
    assert_eq!(tree(&c), ["u1 a1 u2 1/1 shown", "-a2 1/1 hidden"]);
}

#[test]
fn a_branch_several_choices_away_can_be_shown_and_nothing_is_lost() {
    let mut c = nested();
    let mut all: Vec<String> = c.branch_tree().into_iter().flat_map(|r| r.ids).collect();
    all.sort();
    // The neighbour arrows still refuse it (its question isn't shown); the tree reaches it.
    assert!(c.switch_version("00000000000000a2").is_err());
    c.show_message("00000000000000a2").unwrap();
    assert_eq!(
        ids(&c),
        [
            "00000000000000u1",
            "00000000000000a1",
            "00000000000000u2",
            "00000000000000a2"
        ]
    );
    assert_eq!(c.branch_count(), 3);
    // Each branch point remembers what it showed last: back to the edit, then to the question
    // again, which brings the reply chosen above and not the newer one.
    c.show_message("00000000000000b2").unwrap();
    assert_eq!(ids(&c)[2..], ["00000000000000v2", "00000000000000b2"]);
    c.switch_version("00000000000000u2").unwrap();
    assert_eq!(ids(&c)[2..], ["00000000000000u2", "00000000000000a2"]);
    let mut now: Vec<String> = c.branch_tree().into_iter().flat_map(|r| r.ids).collect();
    now.sort();
    assert_eq!(now, all);
    // The remembered branches survive a save and a load.
    let back = Chat::parse(&c.to_json_string()).unwrap();
    assert_eq!(tree(&back), tree(&c));
    // Showing what is shown, or what isn't there, changes nothing.
    let before = c.to_json_string();
    c.show_message("00000000000000a2").unwrap();
    assert!(c.show_message("00000000000000zz").is_err());
    assert_eq!(c.to_json_string(), before);
}

#[test]
fn a_loop_in_a_damaged_file_ends_and_changes_nothing() {
    let mut c = base();
    let entry = |id: &str, parent: &str| {
        JsonValue::parse(&format!(
            r#"{{"parent":"{parent}","message":{{"id":"{id}","role":"user","content":"x"}}}}"#
        ))
        .unwrap()
    };
    c.set(
        BRANCHES,
        JsonValue::Array(vec![
            entry("00000000000000x1", "00000000000000x2"),
            entry("00000000000000x2", "00000000000000x1"),
            entry("00000000000000x3", "gone"),
        ]),
    );
    let before = c.to_json_string();
    assert!(c.show_message("00000000000000x1").is_err());
    assert!(c.show_message("00000000000000x3").is_err());
    assert_eq!(tree(&c), ["u1 a1 u2 a2 1/1 shown"]);
    assert_eq!(c.same_line("00000000000000x1").len(), 2);
    assert_eq!(c.to_json_string(), before);
}

#[test]
fn a_line_is_what_comes_before_and_after_a_message_and_no_other_branch() {
    let c = nested();
    let line = |id: &str| {
        let mut l: Vec<String> = c
            .same_line(id)
            .into_iter()
            .map(|id| id[14..].to_owned())
            .collect();
        l.sort();
        l.join(" ")
    };
    assert_eq!(line("00000000000000u1"), "a1 a2 a3 b2 u1 u2 v2");
    assert_eq!(line("00000000000000a2"), "a1 a2 u1 u2");
    assert_eq!(line("00000000000000u2"), "a1 a2 a3 u1 u2");
    assert_eq!(line("00000000000000b2"), "a1 b2 u1 v2");
}

#[test]
fn a_very_long_chat_with_many_versions_has_a_tree() {
    // Deep and wide, so the walk may not recurse.
    let mut c = chat(Vec::new());
    for i in 0..3000 {
        let role = if i % 2 == 0 { "user" } else { "assistant" };
        c.messages_mut().push(msg(
            &format!("{i:016}"),
            role,
            "x",
            &format!("2026-01-01T00:{:02}:{:02}.000Z", i / 60, i % 60),
        ));
        if i % 2 == 1 {
            c.fork_at(i).unwrap();
            c.messages_mut().push(msg(
                &format!("b{i:015}"),
                role,
                "y",
                "2026-01-02T00:00:00.000Z",
            ));
        }
    }
    let rows = c.branch_tree();
    assert_eq!(rows.iter().map(|r| r.ids.len()).sum::<usize>(), 4500);
    c.show_message(&format!("{:016}", 1)).unwrap();
    assert_eq!(c.messages().len(), 2);
}
