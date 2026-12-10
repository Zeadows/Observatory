use super::*;
use crate::permissions::engine::{
    Approval, CallFacts, CallScope, PolicyState, command_verdict, evaluate,
};
use crate::permissions::model::{Capability, Decision, ProfileId, Scope};
use crate::permissions::rules::SavedRule;
use observatory_ollama::CancelToken;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "observatory-command-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn plan(dir: &Temp, fixture: &str) -> Plan {
    let root = policy::norm(&dir.0);
    let executable = std::env::current_exe().unwrap();
    Plan {
        program: "fixture".into(),
        target: executable.canonicalize().unwrap(),
        executable,
        args: ["--ignored", "--exact", "--nocapture", fixture]
            .map(str::to_owned)
            .to_vec(),
        place: Allowed {
            abs: root.clone(),
            root,
        },
        env: environment(),
    }
}

fn fixture(name: &str) -> String {
    format!("dev::commands::tests::{name}")
}

#[test]
fn command_caps_and_environment_are_validated() {
    assert_eq!(validate_limits(&Value::Null).unwrap(), limits(None));
    for bad in [
        json!({"seconds": 301}),
        json!({"perReply": 0}),
        json!({"outputBytes": 10241}),
        json!({"seconds": 2.5}),
        json!({"unknown": 1}),
        json!([]),
    ] {
        assert!(validate_limits(&bad).is_err(), "{bad}");
    }
    assert_eq!(
        limits(Some(&json!({"seconds": 2, "perReply": 500}))),
        json!({
            "seconds": 2, "perReply": 5, "outputBytes": 8192
        })
    );
    let names = environment()
        .into_iter()
        .map(|(name, _)| name)
        .collect::<Vec<_>>();
    assert!(names.contains(&"PATH"));
    assert!(names.contains(&"CARGO_NET_OFFLINE"));
    assert!(!names.iter().any(|name| {
        ["TOKEN", "SECRET", "KEY"]
            .iter()
            .any(|word| name.contains(word))
    }));
}

#[test]
fn command_rules_are_distinct_from_lookup_approvals_and_match_whole_arguments() {
    let dir = Temp::new();
    let mut plan = plan(&dir, &fixture("output_fixture"));
    let project = plan.place.root.to_str().unwrap().to_owned();
    plan.args = vec!["test".into(), "--offline".into()];
    let rule = Rule {
        project: project.clone(),
        executable: plan.executable.to_str().unwrap().into(),
        arg_prefix: vec!["test".into()],
    };
    let folder = Scope::folder(project.clone());
    let mut state = PolicyState {
        profile: Some(ProfileId::Coding),
        workspace: vec![project.clone()],
        approvals: vec![Approval {
            chat: "test".into(),
            capability: Capability::Execute,
            scope: folder.clone(),
            tool: NAME.into(),
        }],
        rules: vec![SavedRule {
            effect: Decision::Allow,
            capability: Capability::Execute,
            scope: folder,
            tool: NAME.into(),
            added_at: "test".into(),
        }],
        ..PolicyState::default()
    };
    let scope = CallScope::Folders(vec![project]);
    let call = CallFacts {
        tool: NAME,
        offered: true,
        scope: &scope,
        lookups_used: 0,
        max_lookups: 5,
        overwrite: false,
        task_folders: &[],
    };
    let mut settings = Settings::default();
    assert_eq!(evaluate(&state, &call).rule, "askCommand");
    settings.set(RULES, JsonValue::from(json!([rule])));
    assert_eq!(
        command_verdict(evaluate(&state, &call), &plan, &settings).rule,
        "commandAllowList"
    );
    plan.args[0] = "test-other".into();
    assert_eq!(
        command_verdict(evaluate(&state, &call), &plan, &settings).decision,
        Decision::Ask
    );
    plan.args[0] = "test".into();
    let other = Temp::new();
    let old_root = std::mem::replace(&mut plan.place.root, other.0.clone());
    assert_eq!(
        command_verdict(evaluate(&state, &call), &plan, &settings).decision,
        Decision::Ask
    );
    plan.place.root = old_root;
    state.rules[0].effect = Decision::Ask;
    assert_eq!(
        command_verdict(evaluate(&state, &call), &plan, &settings).rule,
        "savedAsk"
    );
    state.rules[0].effect = Decision::Deny;
    assert_eq!(
        command_verdict(evaluate(&state, &call), &plan, &settings).rule,
        "savedDeny"
    );
    let limited = CallFacts {
        lookups_used: 5,
        ..call
    };
    assert_eq!(evaluate(&state, &limited).rule, "limit");
    state.profile = Some(ProfileId::ChatOnly);
    assert_eq!(evaluate(&state, &call).rule, "profile");
}

#[test]
fn command_start_directory_must_be_checked() {
    let dir = Temp::new();
    let outside = Temp::new();
    let workspace = vec![dir.0.to_str().unwrap().to_owned()];
    assert!(working_folder(&workspace, &json!({"cwd": outside.0})).is_err());
    assert!(working_folder(&workspace, &json!({"cwd": "../outside"})).is_err());
    assert!(working_folder(&workspace, &json!({"cwd": "."})).is_ok());
    std::fs::write(dir.0.join("file.txt"), b"fixture").unwrap();
    let call = json!({"cwd": "file.txt", "program": "unused", "args":[]});
    assert!(
        Plan::prepare(&workspace, &call)
            .err()
            .unwrap()
            .contains("must be a folder")
    );
}

#[test]
fn a_broad_rule_cannot_approve_inline_code() {
    let dir = Temp::new();
    let mut plan = plan(&dir, &fixture("output_fixture"));
    for (program, test, inline) in [
        (
            "python3.12.exe",
            &["-m", "pytest"][..],
            &["-ic", "pass"][..],
        ),
        ("node.exe", &["--test"][..], &["--eval=1"][..]),
    ] {
        plan.program = program.into();
        plan.executable = dir.0.join(program);
        let mut rule = Rule {
            project: plan.place.root.to_str().unwrap().into(),
            executable: plan.executable.to_str().unwrap().into(),
            arg_prefix: Vec::new(),
        };
        plan.args = test.iter().map(|s| (*s).to_owned()).collect();
        assert!(rule.matches(&plan));
        plan.args = inline.iter().map(|s| (*s).to_owned()).collect();
        assert!(!rule.matches(&plan));
        rule.arg_prefix = plan.args.clone();
        assert!(!rule.valid());
    }
}

#[test]
fn cargo_runs_under_its_path_entry_name() {
    let dir = Temp::new();
    let workspace = vec![dir.0.to_str().unwrap().to_owned()];
    let call = json!({"cwd": ".", "program": "cargo", "args": ["--version"]});
    let plan = Plan::prepare(&workspace, &call).unwrap();
    let output = run(&plan, &limits(None), &CancelToken::default());
    assert_eq!(output.details["exitCode"], 0, "{}", output.model);
    assert!(
        output.details["stdout"]
            .as_str()
            .unwrap()
            .starts_with("cargo "),
        "{}",
        output.model
    );
}

#[test]
#[ignore = "spawned by the bounded command-output test"]
fn output_fixture() {
    println!("{}last stdout line", "a".repeat(15000));
    eprintln!("{}last stderr line", "b".repeat(15000));
    std::process::exit(7);
}

#[test]
fn command_captures_capped_output_and_its_exit_code() {
    let dir = Temp::new();
    let output = run(
        &plan(&dir, &fixture("output_fixture")),
        &limits(Some(&json!({"seconds": 5, "outputBytes": 512}))),
        &CancelToken::new(),
    );
    assert!(output.launched, "{:?}", output.details);
    assert_eq!(output.details["exitCode"], 7);
    assert_eq!(output.details["truncated"], true);
    assert!(
        output.details["stdout"]
            .as_str()
            .unwrap()
            .ends_with("last stdout line\n")
            || output.details["stdout"]
                .as_str()
                .unwrap()
                .ends_with("last stdout line\r\n")
    );
    assert!(output.model.starts_with("Exit code: 7"));
    assert!(output.model.contains("last stderr line"));
    assert!(output.model.contains("Output was shortened"));
}

#[test]
#[ignore = "spawned by the command cleanup tests"]
fn descendant_fixture() {
    std::thread::sleep(Duration::from_secs(2));
    std::fs::write("descendant-alive", b"fixture").unwrap();
}

fn start_descendant() {
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", &fixture("descendant_fixture")])
        .spawn()
        .unwrap();
    // The test runner under test must reap/kill this process tree.
    drop(child);
    std::fs::write("descendant-ready", b"fixture").unwrap();
}

#[test]
#[ignore = "spawned by the command cleanup tests"]
fn parent_exits_fixture() {
    start_descendant();
}

#[test]
#[ignore = "spawned by the command cleanup tests"]
fn parent_waits_fixture() {
    start_descendant();
    std::thread::sleep(Duration::from_secs(10));
}

#[test]
fn command_cleans_up_descendants_after_stop_timeout_and_normal_exit() {
    // Run the three independent trees together so observing the grandchildren takes 2.3 s once.
    std::thread::scope(|scope| {
        for (fixture_name, expected) in [
            ("parent_exits_fixture", "exited"),
            ("parent_waits_fixture", "timed out"),
            ("parent_waits_fixture", "stopped"),
        ] {
            scope.spawn(move || {
                let dir = Temp::new();
                let token = CancelToken::new();
                let config = limits(Some(
                    &json!({"seconds": if expected == "timed out" { 1 } else { 5 }}),
                ));
                std::thread::scope(|scope| {
                    if expected == "stopped" {
                        scope.spawn(|| {
                            let deadline = Instant::now() + Duration::from_secs(3);
                            while !dir.0.join("descendant-ready").exists()
                                && Instant::now() < deadline
                            {
                                std::thread::sleep(Duration::from_millis(10));
                            }
                            token.cancel();
                        });
                    }
                    let result = run(&plan(&dir, &fixture(fixture_name)), &config, &token);
                    assert_eq!(result.status, expected, "{:?}", result.details);
                    assert!(
                        dir.0.join("descendant-ready").is_file(),
                        "fixture never spawned a child"
                    );
                });
                std::thread::sleep(Duration::from_millis(2300));
                assert!(
                    !dir.0.join("descendant-alive").exists(),
                    "{expected} left a running child"
                );
            });
        }
    });
}
