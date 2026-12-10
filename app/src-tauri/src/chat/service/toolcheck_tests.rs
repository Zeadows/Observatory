//! H1: the call checker's corrections, as a small model would meet them.

use super::*;
use crate::dev::tools::tool_definitions;
use serde_json::json;

fn defs() -> Vec<Value> {
    tool_definitions()
}

fn correction(c: Check) -> (&'static str, String) {
    match c {
        Check::Correct { kind, text } => (kind, text),
        Check::Run(v) => panic!("expected a correction, got Run({v})"),
    }
}

#[test]
fn a_write_tool_is_told_plainly_that_this_mode_only_reads() {
    let text = unknown_tool("write_file", &defs(), true);
    assert!(text.starts_with("No tool named write_file: in this mode you can only read files"));
    assert!(text.contains("list_folder, read_file, search_text, find_files"));
    assert!(text.contains("say exactly what to change"));
    for name in [
        "edit_file",
        "run_command",
        "bash",
        "apply_patch",
        "create_folder",
    ] {
        assert!(
            unknown_tool(name, &defs(), true).contains("only read files"),
            "{name}"
        );
    }
}

#[test]
fn a_near_miss_gets_the_right_tool_and_its_shape() {
    let text = unknown_tool("grep", &defs(), true);
    assert_eq!(
        text,
        "No tool named grep. Available: list_folder, read_file, search_text, find_files. \
         Did you mean search_text {\"query\": \"<text>\", \"path\": \"<text, optional>\"}?"
    );
    assert!(unknown_tool("read", &defs(), true).contains("Did you mean read_file {"));
    assert!(unknown_tool("ls", &defs(), true).contains("Did you mean list_folder {"));
    // Nothing close: the list only.
    assert_eq!(
        unknown_tool("weather", &defs(), true),
        "No tool named weather. Available: list_folder, read_file, search_text, find_files."
    );
}

#[test]
fn a_model_made_name_is_quoted_short_and_on_one_line() {
    let text = unknown_tool(&format!("evil\nname{}", "x".repeat(200)), &defs(), true);
    assert!(!text.contains('\n'));
    assert!(text.len() < 200);
}

#[test]
fn good_arguments_run_and_whole_number_text_becomes_a_number() {
    assert_eq!(
        check_arguments("read_file", &json!({"path": "a.txt"}), &defs()),
        Check::Run(json!({"path": "a.txt"}))
    );
    assert_eq!(
        check_arguments(
            "read_file",
            &json!({"path": "a.txt", "start_line": "40"}),
            &defs()
        ),
        Check::Run(json!({"path": "a.txt", "start_line": 40}))
    );
    assert_eq!(
        check_arguments(
            "read_file",
            &json!("{\"path\": \"a.txt\", \"start_line\": 7.0}"),
            &defs()
        ),
        Check::Run(json!({"path": "a.txt", "start_line": 7}))
    );
    // A number searched for is text to the tool.
    assert!(matches!(
        check_arguments("search_text", &json!({"query": 404}), &defs()),
        Check::Run(_)
    ));
}

#[test]
fn bad_arguments_get_one_precise_correction_with_the_shape() {
    let (kind, text) = correction(check_arguments(
        "read_file",
        &json!({"file_path": "a.txt"}),
        &defs(),
    ));
    assert_eq!(kind, "missing_argument");
    assert_eq!(
        text,
        "read_file needs \"path\". You sent file_path, which it doesn't take. Call it as \
         read_file {\"path\": \"<text>\", \"start_line\": <whole number, optional>}."
    );
    let (kind, _) = correction(check_arguments(
        "search_text",
        &json!({"query": "  "}),
        &defs(),
    ));
    assert_eq!(kind, "missing_argument");
    let (kind, text) = correction(check_arguments(
        "read_file",
        &json!({"path": "a", "start_line": "the middle"}),
        &defs(),
    ));
    assert_eq!(kind, "wrong_type");
    assert!(text.starts_with("\"start_line\" for read_file must be a whole number."));
    let (kind, _) = correction(check_arguments(
        "find_files",
        &json!({"pattern": ["*.md"]}),
        &defs(),
    ));
    assert_eq!(kind, "wrong_type");
    let (kind, _) = correction(check_arguments("list_folder", &json!("not json"), &defs()));
    assert_eq!(kind, "bad_json");
    let (kind, _) = correction(check_arguments("list_folder", &json!([1, 2]), &defs()));
    assert_eq!(kind, "bad_json");
    let (kind, _) = correction(check_arguments(
        "read_file",
        &json!({"note": "arguments left out: 9000 bytes, over the limit"}),
        &defs(),
    ));
    assert_eq!(kind, "oversized_arguments");
}

#[test]
fn an_enum_argument_must_be_one_of_its_values() {
    let skill = crate::skills::session::load_skill_definition(&["debugging".to_owned()]);
    let (kind, text) = correction(check_arguments(
        "load_skill",
        &json!({"name": "debug"}),
        std::slice::from_ref(&skill),
    ));
    assert_eq!(kind, "wrong_type");
    assert!(text.contains("one of: debugging"));
    assert!(matches!(
        check_arguments("load_skill", &json!({"name": "debugging"}), &[skill]),
        Check::Run(_)
    ));
}

#[test]
fn repeats_are_the_same_call_whatever_the_key_order_or_spacing() {
    assert_eq!(
        call_key("read_file", &json!({"path": "a.txt", "start_line": 1})),
        call_key("read_file", &json!({"start_line": 1, "path": " a.txt "}))
    );
    assert_ne!(
        call_key("read_file", &json!({"path": "a.txt", "start_line": 1})),
        call_key("read_file", &json!({"path": "a.txt", "start_line": 2}))
    );
    assert_ne!(
        call_key("read_file", &json!({"path": "a"})),
        call_key("list_folder", &json!({"path": "a"}))
    );
}

#[test]
fn the_reminders_and_stop_notes_read_plainly() {
    assert_eq!(nearly_text(3), None);
    assert!(nearly_text(1).unwrap().contains("1 lookup left"));
    assert_eq!(
        stop_text(
            StopReason::Budget,
            &[("lookups", 8), ("changes", 20), ("commands", 5)]
        ),
        "You have used all available tools for this reply (limits of 8 lookups, 20 changes, 5 commands). Answer now with what you have."
    );
    assert!(stop_text(StopReason::Repeats, &[]).contains("same lookup"));
    assert!(stop_text(StopReason::Corrections, &[]).contains("3 tool calls"));
}
