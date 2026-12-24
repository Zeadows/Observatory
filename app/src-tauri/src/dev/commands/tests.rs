use super::*;
use crate::permissions::engine::{
    Approval, CallFacts, CallScope, PolicyState, command_verdict, evaluate,
};
use crate::permissions::model::{Capability, Decision, ProfileId, Scope};
use crate::permissions::rules::SavedRule;
use observatory_ollama::CancelToken;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::test_support::TempDir as Temp;

fn temp() -> Temp {
    let mut dir = Temp::in_workspace();
    dir.0 = PathBuf::from(crate::data::folders::explorer_path(
        &dir.0.canonicalize().unwrap(),
    ));
    dir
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
        folders: vec![root.clone()],
        remote: false,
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
fn preflight_corrects_only_explicit_argv_forms() {
    for (program, args, expected) in [
        (
            "python",
            vec!["python.exe", "pytest", "-q"],
            vec!["-m", "pytest", "-q"],
        ),
        (
            "python",
            vec!["python", "-c", "print(1)"],
            vec!["-c", "print(1)"],
        ),
        (
            "node",
            vec!["node run-tests.mjs"],
            vec!["node run-tests.mjs"],
        ),
        (
            "cargo.exe",
            vec!["cargo", "test", "--ignored", "--offline"],
            vec!["test", "--offline", "--", "--ignored"],
        ),
        (
            "cargo",
            vec!["test", "-- --include-ignored"],
            vec!["test", "--", "--include-ignored"],
        ),
        (
            "cargo",
            vec!["test", "--include-ignored", "--", "--nocapture"],
            vec!["test", "--", "--include-ignored", "--nocapture"],
        ),
        (
            "cargo",
            vec!["check", "-- --include-ignored"],
            vec!["check", "-- --include-ignored"],
        ),
    ] {
        let normalized = preflight(&[], json!({"program": program, "args": args, "cwd": "."}));
        assert_eq!(normalized["args"], json!(expected));
        if normalized["args"][0] == "-c" {
            assert!(inline_code(
                Path::new(program),
                &expected.into_iter().map(str::to_owned).collect::<Vec<_>>()
            ));
        }
    }
}

#[test]
fn preflight_leaves_a_lone_repeated_program_for_the_regular_checks() {
    for program in ["python", "node", "cargo.exe"] {
        let call = json!({"program": program, "args": [program], "cwd": "."});
        assert_eq!(preflight(&[], call.clone()), call);
    }
    // Only the repeat goes: the rest of the arguments stay.
    let fixed = preflight(
        &[],
        json!({"program": "python", "args": ["python", "main.py"], "cwd": "."}),
    );
    assert_eq!(fixed["args"], json!(["main.py"]));
}

#[test]
fn a_command_reads_as_plain_text_with_odd_arguments_quoted() {
    let call = |program: &str, args: Value| json!({"program": program, "args": args, "cwd": "."});
    assert_eq!(
        describe(&call("python", json!(["-m", "pytest", "tests"]))),
        "python -m pytest tests (in .)"
    );
    assert_eq!(
        describe(&call("node", json!(["node run-tests.mjs"]))),
        r#"node "node run-tests.mjs" (in .)"#
    );
    assert_eq!(describe(&call("cargo", json!([""]))), r#"cargo "" (in .)"#);
    assert_eq!(describe(&json!({"program": "git"})), "git");
}

#[test]
fn preflight_only_corrects_a_missing_unambiguous_root_prefix() {
    let dir = temp();
    let root = dir.0.join("repo");
    let second = dir.0.join("other").join("repo");
    std::fs::create_dir_all(root.join("tests")).unwrap();
    std::fs::create_dir_all(second.join("tests")).unwrap();
    let folders = [
        root.to_str().unwrap().to_owned(),
        second.to_str().unwrap().to_owned(),
    ];
    let call = |cwd: &str| json!({"program": "cargo", "args": ["test"], "cwd": cwd});
    assert_eq!(preflight(&folders[..1], call("repo"))["cwd"], json!(root));
    assert_eq!(
        preflight(&folders[..1], call("repo/tests"))["cwd"],
        json!(root.join("tests"))
    );
    assert_eq!(preflight(&folders, call("repo/tests")), call("repo/tests"));
    assert!(
        working_folder(&folders, &call("repo/tests"))
            .unwrap_err()
            .contains("`.`")
    );
    std::fs::write(root.join("repo"), "").unwrap();
    assert_eq!(preflight(&folders[..1], call("repo")), call("repo"));
    assert!(
        working_folder(&folders[..1], &call("repo"))
            .unwrap_err()
            .contains("`.`")
    );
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
        json!({"blockServices": 1}),
        json!([]),
    ] {
        assert!(validate_limits(&bad).is_err(), "{bad}");
    }
    assert_eq!(
        limits(Some(&json!({"seconds": 2, "perReply": 500}))),
        json!({
            "seconds": 2, "perReply": 20, "outputBytes": 8192, "blockServices": false
        })
    );
    let on = json!({"blockServices": true});
    assert_eq!(validate_limits(&on).unwrap()["blockServices"], true);
    let names = environment()
        .into_iter()
        .map(|(name, _)| name)
        .collect::<Vec<_>>();
    assert!(names.contains(&"PATH"));
    assert!(names.contains(&"CARGO_NET_OFFLINE"));
    let env = environment();
    assert!(env.contains(&("NO_PROXY", "localhost,127.0.0.1,::1".into())));
    #[cfg(windows)]
    assert!(env.contains(&("NoDefaultCurrentDirectoryInExePath", "1".into())));
    #[cfg(not(windows))]
    assert!(env.contains(&("no_proxy", "localhost,127.0.0.1,::1".into())));
    assert!(!names.iter().any(|name| {
        ["TOKEN", "SECRET", "KEY"]
            .iter()
            .any(|word| name.contains(word))
    }));
}

#[test]
fn command_rules_are_distinct_from_lookup_approvals_and_match_whole_arguments() {
    let dir = temp();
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
        command_verdict(evaluate(&state, &call), &plan, &settings, state.mode).rule,
        "commandAllowList"
    );
    plan.args[0] = "test-other".into();
    assert_eq!(
        command_verdict(evaluate(&state, &call), &plan, &settings, state.mode).decision,
        Decision::Ask
    );
    plan.args[0] = "test".into();
    let other = temp();
    let old_root = std::mem::replace(&mut plan.place.root, other.0.clone());
    assert_eq!(
        command_verdict(evaluate(&state, &call), &plan, &settings, state.mode).decision,
        Decision::Ask
    );
    plan.place.root = old_root;
    state.rules[0].effect = Decision::Ask;
    assert_eq!(
        command_verdict(evaluate(&state, &call), &plan, &settings, state.mode).rule,
        "savedAsk"
    );
    state.rules[0].effect = Decision::Deny;
    assert_eq!(
        command_verdict(evaluate(&state, &call), &plan, &settings, state.mode).rule,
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
    let dir = temp();
    let outside = temp();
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
    let dir = temp();
    let mut plan = plan(&dir, &fixture("output_fixture"));
    let cases: &[(&str, &[&str])] = &[
        ("python3.12.exe", &["-ic", "pass"]),
        ("python3.13t", &["-c", "pass"]),
        ("pythonw3.13t.exe", &["-c", "pass"]),
        ("python3.13w", &["-c", "pass"]),
        ("node.exe", &["--eval=1"]),
        ("node", &["--eval", "1"]),
        ("node", &["-p", "1"]),
        ("node", &["--print", "1"]),
        ("node", &["--import", "data:text/javascript,0"]),
        ("nodejs", &["--import=data:text/javascript,0"]),
        ("ruby", &["-e", "0"]),
        ("perl", &["-e", "0"]),
        ("perl", &["-E", "0"]),
        ("php", &["-r", "0;"]),
        ("deno", &["eval", "0"]),
        ("uv", &["--quiet", "run", "pytest"]),
        ("poetry", &["run", "pytest"]),
        ("pipx", &["run", "pytest"]),
        ("npx", &["eslint"]),
        ("pnpm", &["dlx", "eslint"]),
        ("yarn", &["dlx", "eslint"]),
        ("bunx", &["eslint"]),
    ];
    for &(program, inline) in cases {
        plan.program = program.into();
        plan.executable = dir.0.join(program);
        let mut rule = Rule {
            project: plan.place.root.to_str().unwrap().into(),
            executable: plan.executable.to_str().unwrap().into(),
            arg_prefix: Vec::new(),
        };
        plan.args = vec!["--version".into()];
        assert_eq!(
            !matches!(program, "npx" | "bunx"),
            rule.matches(&plan),
            "{program}"
        );
        plan.args = inline.iter().map(|s| (*s).to_owned()).collect();
        assert!(!rule.matches(&plan), "{program} {inline:?}");
        rule.arg_prefix = plan.args.clone();
        assert!(!rule.valid(), "{program} {inline:?}");
    }
}

#[test]
fn saved_prefixes_cannot_expand_command_scope() {
    let dir = temp();
    let outside = temp();
    let outside = outside.0.to_str().unwrap();
    let cases: &[(&str, &[&str])] = &[
        (
            "cargo",
            &["--config", "target.x86_64-unknown-linux-gnu.runner=other"],
        ),
        ("cargo", &["--config=build.rustc-wrapper=other"]),
        ("cargo", &["--manifest-path", outside]),
        ("cargo", &["--target-dir", "../outside"]),
        ("cargo", &["-Zunstable-options"]),
        ("cargo", &["+nightly"]),
        ("npm", &["--prefix", outside]),
        ("npm", &["--workspace=../outside"]),
        ("npm", &["--", "other"]),
        ("pnpm", &["-C.."]),
        ("pnpm", &["--dir", outside]),
        ("pnpm", &["--filter", "../outside"]),
        ("pnpm", &["-F../outside"]),
        ("yarn", &["--cwd", outside]),
        ("yarn", &["workspace", "../outside", "test"]),
        ("fixture", &[outside]),
        ("fixture", &["../outside"]),
    ];
    let mut plan = plan(&dir, &fixture("output_fixture"));
    for &(program, suffix) in cases {
        plan.program = program.into();
        plan.executable = dir.0.join(program);
        let rule = Rule {
            project: plan.place.root.to_str().unwrap().into(),
            executable: plan.executable.to_str().unwrap().into(),
            arg_prefix: vec!["test".into()],
        };
        plan.args = vec!["test".into(), "--verbose".into()];
        assert!(rule.matches(&plan), "{program}");
        plan.args.extend(suffix.iter().map(|arg| (*arg).to_owned()));
        assert!(!rule.matches(&plan), "{program} {:?}", plan.args);
    }
    plan.args = vec!["./output/new.txt".into()];
    assert!(args_stay_in_project(&plan));
}

#[test]
fn an_argument_cannot_reach_outside_via_a_project_link() {
    let dir = temp();
    let outside = temp();
    let link = dir.0.join("linked");
    // Final review §6: the link first, then its target (this was reversed, so it always skipped).
    if !crate::test_support::junction_or_skip(&link, &outside.0, "command path fixture") {
        return;
    }
    let mut plan = plan(&dir, &fixture("output_fixture"));
    plan.args = vec!["linked/new.txt".into()];
    assert!(!args_stay_in_project(&plan));
}

#[test]
fn invisible_formatting_is_refused_before_approval() {
    let dir = temp();
    let workspace = vec![dir.0.to_str().unwrap().to_owned()];
    for c in [
        '\u{00ad}', '\u{200b}', '\u{200f}', '\u{202a}', '\u{202e}', '\u{2066}', '\u{2069}',
        '\u{feff}',
    ] {
        let call = json!({"cwd": ".", "program": "cargo", "args": [format!("te{c}st")]});
        assert!(
            Plan::prepare(&workspace, &call)
                .err()
                .unwrap()
                .contains("invisible format characters")
        );
    }
    assert!(valid_args(&["日本語".into()]));
}

#[cfg(windows)]
#[test]
fn windows_rules_match_executable_case_and_display_spelling() {
    let dir = temp();
    let mut plan = plan(&dir, &fixture("output_fixture"));
    plan.executable = plan.executable.canonicalize().unwrap();
    let rule = Rule {
        project: plan.place.root.to_str().unwrap().into(),
        executable: crate::data::folders::explorer_path(&plan.executable).to_uppercase(),
        arg_prefix: plan.args.clone(),
    };
    assert!(rule.matches(&plan));
}

#[test]
fn cargo_runs_under_its_path_entry_name() {
    let dir = temp();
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
    let dir = temp();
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

/// Windows limits neither files nor the network for a command, and the record claims neither.
/// A command that never started has no such record. (Linux: `sandbox/tests.rs`.)
#[cfg(windows)]
#[test]
fn the_record_says_windows_did_not_limit_the_command() {
    let dir = temp();
    let candidate = plan(&dir, &fixture("output_fixture"));
    let output = run(&candidate, &limits(None), &CancelToken::new());
    assert!(output.launched);
    let record = &output.details["sandbox"];
    assert_eq!(record["writesLimited"], false);
    assert_eq!(record["readsLimited"], false);
    assert_eq!(record["network"], "settings");
    assert_eq!(record["mechanism"], Value::Null);
    for empty in [
        "writable",
        "ownFolders",
        "sharedFolders",
        "skipped",
        "gaps",
        "alsoBlocked",
        "redirected",
    ] {
        assert_eq!(record[empty], json!([]), "{empty}");
    }
    assert!(record["reason"].as_str().unwrap().starts_with("Windows "));
    let stopped = CancelToken::new();
    stopped.cancel();
    let output = run(&candidate, &limits(None), &stopped);
    assert!(!output.launched);
    assert!(output.details.get("sandbox").is_none());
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
                let dir = temp();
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
                    if expected == "timed out" {
                        assert!(
                            result.model.contains("1-second time limit"),
                            "{}",
                            result.model
                        );
                    }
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

#[cfg(target_os = "linux")]
#[test]
#[ignore = "spawned by the signal reporting test"]
fn signal_fixture() {
    unsafe { libc::raise(libc::SIGTERM) };
}

#[cfg(target_os = "linux")]
#[test]
fn command_reports_when_a_signal_killed_it() {
    let dir = temp();
    let output = run(
        &plan(&dir, &fixture("signal_fixture")),
        &limits(None),
        &CancelToken::new(),
    );
    assert_eq!(output.status, "killed");
    assert!(output.details["exitCode"].is_null());
    assert!(
        output.model.contains("killed by signal 15"),
        "{}",
        output.model
    );
}

#[test]
fn h4_floor_blocks_protected_programs_and_paths_before_launch() {
    let dir = temp();
    let outside = temp();
    let mut candidate = plan(&dir, &fixture("output_fixture"));
    let sibling = outside.0.to_str().unwrap();
    let blocked: &[(&str, &[&str])] = &[
        ("node", &[sibling]),
        (
            "cargo",
            &["test", "--manifest-path", "../sibling/Cargo.toml"],
        ),
        ("python", &[".env"]),
        ("git", &["clean", "-xdf"]),
    ];
    for (program, args) in blocked {
        candidate.program = (*program).into();
        candidate.args = args.iter().map(|arg| (*arg).to_owned()).collect();
        assert!(safety::validate(&candidate).is_err(), "{program} {args:?}");
    }
    #[cfg(windows)]
    for (program, args) in [
        ("DiSkPaRt.ExE", vec![]),
        ("BCDEDIT.cmd", vec![]),
        ("reg.EXE", vec!["ADD", r"HKLM\Example"]),
        ("powershell.exe", vec!["-Command", "Stop-Computer"]),
        ("cmd.exe", vec!["/c", r"rd /s ..\sibling"]),
        ("cmd.exe", vec!["/c", r"rd /s C:\"]),
    ] {
        candidate.program = program.into();
        candidate.args = args.into_iter().map(str::to_owned).collect();
        assert!(safety::validate(&candidate).is_err(), "{program}");
    }
    #[cfg(not(windows))]
    for (program, args) in [
        ("systemctl", vec!["--user", "stop", "sample.service"]),
        ("rm", vec!["-rf", "--", "../sibling"]),
        ("mkfs.ext4", vec![]),
    ] {
        candidate.program = program.into();
        candidate.args = args.into_iter().map(str::to_owned).collect();
        assert!(safety::validate(&candidate).is_err(), "{program}");
    }
}

#[test]
fn h4_git_config_and_hook_writes_are_blocked_by_the_floor() {
    let dir = temp();
    let mut candidate = plan(&dir, &fixture("output_fixture"));
    candidate.program = "git".into();
    for args in [
        &["config", "core.hooksPath", "hooks"][..],
        &[
            "-C",
            ".",
            "config",
            "--local",
            "--unset",
            "remote.origin.url",
        ],
        &["config", "set", "branch.main.remote", "origin"],
        &["--no-pager", "remote", "set-url", "origin", "example"],
        &["remote", "add", "origin", "example"],
        &["-c", "core.hooksPath=hooks", "status"],
        &["branch", "--set-upstream-to=origin/main"],
        &["hook", "run", "pre-commit"],
        // Aliases and other per-invocation configuration can run programs.
        &["-c", "alias.x=!calc", "x"],
        &["-c", "core.pager=calc", "log"],
        &["--config-env=core.sshCommand=X", "fetch"],
        &["--exec-path=.", "status"],
        // Bundled short options and abbreviated long options.
        &["push", "-fu", "origin", "main"],
        &["push", "--set-up", "origin", "main"],
        &["branch", "-vd", "old"],
        &["branch", "--set-u=origin/main"],
        &["checkout", "-bt", "x", "origin/main"],
        &["switch", "--tr", "origin/main"],
        &["init"],
        &["sparse-checkout", "set", "src"],
        &["maintenance", "register"],
    ] {
        candidate.args = args.iter().map(|arg| (*arg).to_owned()).collect();
        assert!(
            safety::validate(&candidate)
                .unwrap_err()
                .contains("configuration or hooks"),
            "{args:?}"
        );
    }
    for args in [
        &["status"][..],
        &["config", "--local", "--get", "core.bare"],
        &["remote", "-v"],
        &["branch", "-a", "-v"],
        &["branch", "--contains", "HEAD"],
        &["checkout", "-b", "feature"],
        &["checkout", "-", "--", "file.txt"],
        &["switch", "--no-track", "-c", "feature"],
        &["push", "-f", "origin", "main"],
        &["--no-pager", "log", "-1"],
    ] {
        candidate.args = args.iter().map(|arg| (*arg).to_owned()).collect();
        assert!(safety::validate(&candidate).is_ok(), "{args:?}");
    }
}

#[test]
fn h4_inline_code_always_asks_except_in_bypass_and_is_blocked_in_plan() {
    use crate::permissions::mode::Mode;
    let dir = temp();
    let mut candidate = plan(&dir, &fixture("output_fixture"));
    candidate.program = "node".into();
    candidate.args = vec!["-e".into(), "1+1".into()];
    assert!(safety::validate(&candidate).is_ok());
    let verdict = crate::permissions::engine::Verdict {
        decision: Decision::Ask,
        rule: "askCommand",
        reason: String::new(),
        capability: Some(Capability::Execute),
        profile: ProfileId::Coding,
        scope: Vec::new(),
    };
    for (mode, want) in [
        (Mode::Manual, Decision::Ask),
        (Mode::AcceptEdits, Decision::Ask),
        (Mode::Plan, Decision::Deny),
        (Mode::Auto, Decision::Ask),
        (Mode::Bypass, Decision::Allow),
    ] {
        assert_eq!(
            command_verdict(verdict.clone(), &candidate, &Settings::default(), mode).decision,
            want
        );
    }
}

#[test]
fn h4_restricted_git_checks_repository_metadata_before_launch() {
    let dir = temp();
    let meta = dir.0.join(".git");
    std::fs::create_dir_all(meta.join("refs").join("heads")).unwrap();
    std::fs::create_dir_all(meta.join("objects")).unwrap();
    std::fs::write(meta.join("HEAD"), b"ref: refs/heads/main\n").unwrap();
    std::fs::write(
        meta.join("config"),
        b"[core]\nrepositoryformatversion = 0\nbare = false\n",
    )
    .unwrap();
    std::fs::write(dir.0.join("README.txt"), b"fixture\n").unwrap();
    let folders = [dir.0.to_str().unwrap().to_owned()];
    let call = json!({"program": "git", "args": ["status", "--short"], "cwd": "."});
    let plan = Plan::prepare(&folders, &call).unwrap_or_else(|error| panic!("{error}"));
    assert!(plan.readonly_git(), "the fixture must qualify");
    let result = run_readonly_git(&plan, &limits(None), &CancelToken::new());
    assert_eq!(result.details["exitCode"], 0, "{}", result.details);
    // Observatory's own arguments reached Git: plain `git status --short` lists README.txt as
    // untracked, and the restricted one leaves untracked files out.
    assert_eq!(result.details["stdout"], "", "{}", result.details);
    std::fs::write(meta.join("config"), b"[include]\npath = ../outside\n").unwrap();
    assert!(!plan.readonly_git(), "includes must fail preflight");
    let result = run_readonly_git(&plan, &limits(None), &CancelToken::new());
    assert!(!result.launched, "a failed preflight must prevent launch");
}

#[test]
fn h4_restricted_git_refuses_hard_links_in_worktree_and_metadata() {
    let dir = temp();
    let outside = temp();
    let external = outside.0.join("external.txt");
    std::fs::write(&external, b"fixture").unwrap();
    std::fs::create_dir(dir.0.join(".git")).unwrap();
    std::fs::write(dir.0.join(".git/HEAD"), b"ref: refs/heads/main\n").unwrap();
    std::fs::write(dir.0.join("README.txt"), b"fixture").unwrap();
    let folders = [dir.0.to_str().unwrap().to_owned()];
    let call = json!({"program": "git", "args": ["diff"], "cwd": "."});
    let candidate = Plan::prepare(&folders, &call).unwrap();
    assert!(candidate.readonly_git());
    for path in ["linked.txt", ".git/index"] {
        let path = dir.0.join(path);
        std::fs::hard_link(&external, &path).unwrap();
        assert!(!candidate.readonly_git());
        let result = run_readonly_git(&candidate, &limits(None), &CancelToken::new());
        assert!(!result.launched);
        assert!(result.model.contains("single-link"));
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn h4_auto_test_trust_is_project_scoped_and_revocable() {
    use crate::permissions::mode::{Mode, TRUST_KEY};
    let dir = temp();
    let other = temp();
    std::fs::write(dir.0.join("Cargo.toml"), "").unwrap();
    let sibling = dir.0.join("sibling");
    std::fs::create_dir(&sibling).unwrap();
    std::fs::write(sibling.join("Cargo.toml"), "").unwrap();
    let folders = [dir.0.to_str().unwrap().to_owned()];
    let args = json!({"program": "cargo", "args": ["test", "--offline"], "cwd": "."});
    let plan = Plan::prepare(&folders, &args).unwrap_or_else(|error| panic!("{error}"));
    let mut settings = Settings::default();
    let verdict = crate::permissions::engine::Verdict {
        decision: Decision::Ask,
        rule: "askCommand",
        reason: String::new(),
        capability: Some(Capability::Execute),
        profile: ProfileId::Coding,
        scope: folders.to_vec(),
    };
    let auto = |settings: &Settings| command_verdict(verdict.clone(), &plan, settings, Mode::Auto);
    assert_eq!(auto(&settings).rule, "trustProject");
    settings.set(TRUST_KEY, JsonValue::from(json!([other.0])));
    assert_eq!(auto(&settings).rule, "trustProject");
    settings.set(TRUST_KEY, JsonValue::from(json!([dir.0])));
    assert_eq!(auto(&settings).rule, "trustedProject");
    assert_eq!(auto(&settings).decision, Decision::Allow);
    let nested = Plan::prepare(
        &folders,
        &json!({"program": "cargo", "args": ["test", "--offline"], "cwd": sibling}),
    )
    .unwrap();
    assert_eq!(
        command_verdict(verdict.clone(), &nested, &settings, Mode::Auto).rule,
        "trustProject"
    );
    use crate::permissions::mode::{project_grant, project_is_trusted};
    settings.set(
        TRUST_KEY,
        JsonValue::from(json!([project_grant("cargo", &sibling)])),
    );
    assert!(project_is_trusted(&settings, "cargo", &sibling));
    std::fs::write(sibling.join("tests.rs"), "changed").unwrap();
    assert!(project_is_trusted(&settings, "cargo", &sibling));
    let with_prefix = dir.0.join("sibling2");
    std::fs::create_dir(&with_prefix).unwrap();
    assert!(!project_is_trusted(&settings, "cargo", &with_prefix));
    #[cfg(windows)]
    {
        assert!(project_is_trusted(
            &settings,
            "cargo",
            &sibling.canonicalize().unwrap()
        ));
        assert!(project_is_trusted(
            &settings,
            "cargo",
            Path::new(&sibling.to_string_lossy().to_ascii_uppercase())
        ));
        assert!(!project_is_trusted(
            &settings,
            "cargo",
            Path::new(r"\\server\share\sibling")
        ));
        assert!(!project_is_trusted(
            &settings,
            "cargo",
            Path::new(r"\\?\UNC\server\share\sibling")
        ));
    }
    assert!(!project_is_trusted(&settings, "npm", &sibling));
    assert!(!project_is_trusted(&settings, "cargo", &dir.0));
    assert_eq!(
        command_verdict(verdict, &plan, &settings, Mode::Plan).decision,
        Decision::Deny
    );
    settings.set(TRUST_KEY, JsonValue::from(json!([])));
    assert!(!crate::permissions::mode::project_is_trusted(
        &settings,
        "cargo",
        &plan.place.root
    ));
}

/// S2/H9: a change made by a model on another computer ends trust in the projects around it
/// and, since folder separation does not prove one project cannot load another's files, in
/// every other project too, inside the workspace or not, so the next local Auto run asks
/// again and says why. Trusting again clears the note.
#[test]
fn a_remote_change_ends_project_trust_until_trusted_again() {
    use crate::permissions::mode::{
        Mode, RemoteChange, TRUST_KEY, changed_remotely, clear_remote_change,
        forget_trust_after_remote_change, grant_trust, project_grant, remote_change,
    };
    let dir = temp();
    let other = temp();
    let outside = temp();
    std::fs::write(dir.0.join("Cargo.toml"), "").unwrap();
    std::fs::write(other.0.join("Cargo.toml"), "").unwrap();
    let folders = [dir.0.to_str().unwrap().to_owned()];
    let plan = Plan::prepare(
        &folders,
        &json!({"program": "cargo", "args": ["test", "--offline"], "cwd": "."}),
    )
    .unwrap();
    let verdict = crate::permissions::engine::Verdict {
        decision: Decision::Ask,
        rule: "askCommand",
        reason: String::new(),
        capability: Some(Capability::Execute),
        profile: ProfileId::Coding,
        scope: folders.to_vec(),
    };
    let auto = |settings: &Settings| command_verdict(verdict.clone(), &plan, settings, Mode::Auto);
    let mut settings = Settings::default();
    settings.set("allowedFolders", JsonValue::from(json!([dir.0, other.0])));
    let trust = json!([project_grant("cargo", &plan.place.root), other.0, outside.0]);
    settings.set(TRUST_KEY, JsonValue::from(trust));
    assert_eq!(auto(&settings).decision, Decision::Allow);
    let generation = crate::permissions::mode::change_generation(&settings);

    assert!(forget_trust_after_remote_change(&mut settings, &folders));
    let asked = auto(&settings);
    assert_eq!(
        (asked.decision, asked.rule),
        (Decision::Ask, "trustProject")
    );
    assert!(
        asked.reason.contains("another computer"),
        "{}",
        asked.reason
    );
    assert!(changed_remotely(&settings, &plan.place.root));
    assert!(crate::permissions::mode::change_generation(&settings) > generation);
    // An unrelated project in the same workspace loses its trust too, and so does one
    // outside it (it can load the changed files, or come back into the workspace later).
    assert!(crate::permissions::mode::trusted_projects(&settings).is_empty());
    assert!(changed_remotely(&settings, &other.0));
    assert_eq!(
        remote_change(&settings, &outside.0),
        Some(RemoteChange::Trusted)
    );
    // Restoring the trust entry alone does not skip the ask while the note remains.
    let mut restored = settings.clone();
    restored.set(TRUST_KEY, JsonValue::from(json!([dir.0])));
    assert_eq!(auto(&restored).rule, "trustProject");

    // Trusting it again here (as the ask's Trust answer does) clears the note.
    grant_trust(&mut settings, "cargo", &plan.place.root);
    assert!(!changed_remotely(&settings, &plan.place.root));
    assert_eq!(auto(&settings).rule, "trustedProject");
    // Nothing trusted nearby: nothing is removed, but the folder is still noted, so a project
    // there that was never trusted hears that its files may have changed.
    let mut fresh = Settings::default();
    assert!(!forget_trust_after_remote_change(&mut fresh, &folders));
    assert_eq!(
        remote_change(&fresh, &plan.place.root),
        Some(RemoteChange::Changed)
    );
    assert_eq!(remote_change(&fresh, &outside.0), None);
    clear_remote_change(&mut fresh, &plan.place.root);
    assert_eq!(remote_change(&fresh, &plan.place.root), None);
    // A later remote change notes it again.
    forget_trust_after_remote_change(&mut fresh, &folders);
    assert_eq!(
        remote_change(&fresh, &plan.place.root),
        Some(RemoteChange::Changed)
    );
}

/// H9: a remote change or command that never finished (the app closed while it ran) may have
/// written after trust was given again here; launch ends that trust. Nothing in progress:
/// launch changes nothing.
#[test]
fn launch_ends_trust_given_while_an_unfinished_remote_change_ran() {
    use crate::permissions::mode::{
        IN_PROGRESS_KEY, TRUST_KEY, begin_remote_change, change_generation, end_remote_change,
        project_grant, project_is_trusted, recheck_at_launch,
    };
    let dir = temp();
    std::fs::write(dir.0.join("Cargo.toml"), "").unwrap();
    let folders = [dir.0.to_str().unwrap().to_owned()];
    let mut settings = Settings::default();
    let id = begin_remote_change(&mut settings, &folders);
    // Trusted again while the remote step was running, then the app stopped.
    settings.set(
        TRUST_KEY,
        JsonValue::from(json!([project_grant("cargo", &dir.0)])),
    );
    let before = change_generation(&settings);
    assert!(recheck_at_launch(&mut settings));
    assert!(!project_is_trusted(&settings, "cargo", &dir.0));
    assert!(change_generation(&settings) > before);
    assert!(!recheck_at_launch(&mut settings), "already rechecked");

    // A finished run ends trust given while it ran, and leaves nothing for launch.
    let id2 = begin_remote_change(&mut settings, &folders);
    assert_ne!(id, id2);
    settings.set(
        TRUST_KEY,
        JsonValue::from(json!([project_grant("cargo", &dir.0)])),
    );
    end_remote_change(&mut settings, id2, &folders);
    assert!(!project_is_trusted(&settings, "cargo", &dir.0));
    assert_eq!(
        settings
            .get(IN_PROGRESS_KEY)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let quiet = settings.clone();
    assert!(!recheck_at_launch(&mut settings));
    assert_eq!(settings, quiet);
}

/// Review step 2/4: a change from another computer also removes the saved command approvals
/// that could run the changed code, so the next local run asks. Since H9, approvals for other
/// projects go too (one project can load another's files); an entry this version cannot read
/// stays.
#[test]
fn a_remote_change_removes_command_approvals_that_could_run_the_changed_code() {
    use crate::permissions::mode::{
        Mode, RemoteChange, changed_remotely, clear_approval_change,
        forget_trust_after_remote_change, remote_change,
    };
    let dir = temp();
    let other = temp();
    let mut plan = plan(&dir, &fixture("output_fixture"));
    plan.args = vec!["test".into()];
    let rule = |project: &Temp| Rule {
        project: project.0.to_str().unwrap().into(),
        executable: plan.executable.to_str().unwrap().into(),
        arg_prefix: vec!["test".into()],
    };
    let unreadable = json!({"project": 7});
    let mut settings = Settings::default();
    settings.set(
        RULES,
        JsonValue::from(json!([rule(&dir), rule(&other), unreadable])),
    );
    let verdict = crate::permissions::engine::Verdict {
        decision: Decision::Ask,
        rule: "askCommand",
        reason: String::new(),
        capability: Some(Capability::Execute),
        profile: ProfileId::Coding,
        scope: vec![dir.0.to_str().unwrap().to_owned()],
    };
    let manual = |s: &Settings| command_verdict(verdict.clone(), &plan, s, Mode::Manual);
    assert_eq!(manual(&settings).rule, "commandAllowList");

    // The changed folder is inside the project: its approval goes, and so does the one for
    // another project (it can load the changed files).
    let changed = dir.0.join("src");
    std::fs::create_dir_all(&changed).unwrap();
    assert!(forget_trust_after_remote_change(
        &mut settings,
        &[changed.to_str().unwrap().to_owned()]
    ));
    let asked = manual(&settings);
    assert_eq!(asked.decision, Decision::Ask);
    assert_ne!(asked.rule, "commandAllowList");
    assert!(rules(&settings).is_empty());
    assert_eq!(
        remote_change(&settings, &other.0),
        Some(RemoteChange::Allowed)
    );
    assert_eq!(
        settings.get(RULES).unwrap().as_array().unwrap().len(),
        1,
        "the unreadable entry is kept"
    );
    // It was never trusted: the next ask says "since you allowed it", not "trusted".
    assert!(!changed_remotely(&settings, &plan.place.root));
    assert_eq!(
        remote_change(&settings, &plan.place.root),
        Some(RemoteChange::Allowed)
    );
    let mut allowed_again = settings.clone();
    clear_approval_change(&mut allowed_again, &plan.place.root);
    assert_eq!(remote_change(&allowed_again, &plan.place.root), None);
    // Nothing left that the change could reach: nothing more changes.
    assert!(!forget_trust_after_remote_change(
        &mut settings,
        &[changed.to_str().unwrap().to_owned()]
    ));

    // A program inside the changed folder loses its approval even for another project.
    let mut inside = rule(&other);
    inside.executable = dir.0.join("tool.exe").to_str().unwrap().into();
    settings.set(RULES, JsonValue::from(json!([inside])));
    assert!(forget_trust_after_remote_change(
        &mut settings,
        &[dir.0.to_str().unwrap().to_owned()]
    ));
    assert!(rules(&settings).is_empty());
}

/// H5: the fast-check arms of the project trust table. Each runner is trusted separately, so
/// trusting the JavaScript syntax check never trusts running the repo's tests with
/// `node --test`, nor the other way round.
#[test]
fn h5_fast_check_runners_need_their_manifest_and_are_trusted_separately() {
    use crate::permissions::mode::{TRUST_KEY, project_grant, project_is_trusted};
    let dir = temp();
    let at = |args: &[&str]| {
        let mut plan = plan(&dir, "unused");
        plan.args = args.iter().map(|arg| (*arg).to_owned()).collect();
        plan
    };
    let runner = |program: &str, args: &[&str]| at(args).project_runner(program).map(|(r, _)| r);
    let tsc = [
        super::super::code_checks::LOCAL_TSC,
        "--noEmit",
        "--pretty",
        "false",
    ];
    let py: Vec<&str> = super::super::code_checks::PY_COMPILE
        .into_iter()
        .chain(["tool.py"])
        .collect();
    std::fs::write(dir.0.join("app.js"), "").unwrap();
    std::fs::write(dir.0.join("tool.py"), "").unwrap();
    // No manifests yet: nothing is recognised as a project task.
    assert_eq!(runner("node", &tsc), None);
    assert_eq!(runner("node", &["--check", "app.js"]), None);
    assert_eq!(runner("python", &py), None);

    std::fs::write(dir.0.join("tsconfig.json"), "{}").unwrap();
    std::fs::write(dir.0.join("package.json"), "{}").unwrap();
    std::fs::write(dir.0.join("pyproject.toml"), "").unwrap();
    // The project's own compiler must exist as a plain file.
    assert_eq!(runner("node", &tsc), None);
    let compiler = dir.0.join(super::super::code_checks::LOCAL_TSC);
    std::fs::create_dir_all(compiler.parent().unwrap()).unwrap();
    std::fs::write(&compiler, "").unwrap();
    assert_eq!(runner("node", &tsc), Some("typescript"));
    assert_eq!(runner("node", &["--check", "app.js"]), Some("javascript"));
    assert_eq!(runner("node", &["--test"]), Some("node"));
    assert_eq!(runner("python", &py), Some("python"));
    assert_eq!(runner("python3", &py), Some("python"));
    // Only plain sources inside the project, and only the exact flags.
    assert_eq!(runner("node", &["--check", "missing.js"]), None);
    assert_eq!(runner("node", &["--check", "tool.py"]), None);
    assert_eq!(
        runner("python", &["-I", "-S", "-m", "py_compile", "tool.py"]),
        None
    );
    assert_eq!(
        runner("python", &super::super::code_checks::PY_COMPILE),
        None
    );
    let mut outside = py.clone();
    outside[5] = "../tool.py";
    assert_eq!(runner("python", &outside), None);

    let (_, project) = at(&["--test"]).project_runner("node").unwrap();
    let mut settings = Settings::default();
    settings.set(
        TRUST_KEY,
        JsonValue::from(json!([project_grant("node", &project)])),
    );
    assert!(project_is_trusted(&settings, "node", &project));
    assert!(!project_is_trusted(&settings, "javascript", &project));
    settings.set(
        TRUST_KEY,
        JsonValue::from(json!([project_grant("javascript", &project)])),
    );
    assert!(project_is_trusted(&settings, "javascript", &project));
    assert!(!project_is_trusted(&settings, "node", &project));
}

/// H5: the Python fast check gets PYTHONPYCACHEPREFIX (and nothing else extra); other Python
/// commands and other programs do not.
#[test]
fn h5_py_compile_writes_bytecode_outside_the_project() {
    let with = |program: &str, args: &[&str]| {
        let mut env = environment();
        let before = env.len();
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        add_check_environment(program, &args, &mut env);
        env.split_off(before)
    };
    let mut py: Vec<&str> = super::super::code_checks::PY_COMPILE.to_vec();
    py.push("tool.py");
    let added = with("python", &py);
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].0, "PYTHONPYCACHEPREFIX");
    let prefix = PathBuf::from(&added[0].1);
    assert_eq!(prefix, super::super::code_checks::pycache_prefix());
    assert!(prefix.is_absolute());
    assert!(prefix.starts_with(std::env::temp_dir()));
    assert_eq!(with("python3", &py).len(), 1);
    assert!(with("python", &["-m", "pytest"]).is_empty());
    assert!(with("node", &py).is_empty());
    assert!(
        !ENV.contains(&"PYTHONPYCACHEPREFIX"),
        "the allowlist is not widened"
    );
}

/// H9 review: trust and a saved approval given before a change from another computer ask
/// again wherever their project is. The attack: a trusted app loads ../lib; the app leaves
/// the workspace; the other computer changes lib; the app is added back. Auto must not run it
/// under the old trust. A grant put back as it was (a restore, a hand edit) is older than the
/// change and asks too. Nothing changes for anyone who never used another computer.
#[test]
fn a_grant_older_than_a_remote_change_asks_wherever_its_project_is() {
    use crate::permissions::mode::{
        GENERATION_KEY, Mode, RemoteChange, TRUST_KEY, changed_remotely, forget_stale_grants,
        forget_trust_after_remote_change, grant_trust, project_grant, project_is_trusted,
        remote_change, rule_is_current, tag_rules,
    };
    let app = temp();
    let lib = temp();
    std::fs::write(app.0.join("Cargo.toml"), "").unwrap();
    let app_folder = app.0.to_str().unwrap().to_owned();
    let lib_folder = lib.0.to_str().unwrap().to_owned();
    let plan = Plan::prepare(
        std::slice::from_ref(&app_folder),
        &json!({"program": "cargo", "args": ["test", "--offline"], "cwd": "."}),
    )
    .unwrap();
    let verdict = crate::permissions::engine::Verdict {
        decision: Decision::Ask,
        rule: "askCommand",
        reason: String::new(),
        capability: Some(Capability::Execute),
        profile: ProfileId::Coding,
        scope: vec![app_folder.clone()],
    };
    let auto = |settings: &Settings| command_verdict(verdict.clone(), &plan, settings, Mode::Auto);
    let rule = Rule {
        project: app_folder.clone(),
        executable: plan.executable.to_str().unwrap().into(),
        arg_prefix: vec!["test".into()],
    };

    // Purely local: plain entries (no count) keep working, and nothing is stale.
    let mut local = Settings::default();
    local.set(
        TRUST_KEY,
        JsonValue::from(json!([project_grant("cargo", &plan.place.root)])),
    );
    local.set(RULES, JsonValue::from(json!([rule])));
    assert_eq!(auto(&local).rule, "trustedProject");
    assert!(rule_is_current(&local, &rule));
    let before = local.clone();
    assert!(!forget_stale_grants(&mut local));
    assert_eq!(local, before);

    let mut settings = Settings::default();
    settings.set(
        "allowedFolders",
        JsonValue::from(json!([app_folder, lib_folder])),
    );
    grant_trust(&mut settings, "cargo", &plan.place.root);
    settings.set(RULES, JsonValue::from(json!([rule])));
    tag_rules(&mut settings, std::slice::from_ref(&rule));
    assert_eq!(auto(&settings).rule, "trustedProject");

    // The app leaves the workspace; the other computer changes lib; the app comes back.
    settings.set("allowedFolders", JsonValue::from(json!([lib_folder])));
    assert!(forget_trust_after_remote_change(
        &mut settings,
        std::slice::from_ref(&lib_folder)
    ));
    settings.set(
        "allowedFolders",
        JsonValue::from(json!([app_folder, lib_folder])),
    );
    let asked = auto(&settings);
    assert_eq!(
        (asked.decision, asked.rule),
        (Decision::Ask, "trustProject")
    );
    assert!(
        asked.reason.contains("another computer"),
        "{}",
        asked.reason
    );
    assert_eq!(
        remote_change(&settings, &plan.place.root),
        Some(RemoteChange::Trusted)
    );
    assert!(rules(&settings).is_empty());

    // Put back as they were (no notes left): still older than the change, so still asked.
    let mut put_back = Settings::default();
    put_back.set(GENERATION_KEY, JsonValue::from(json!(1)));
    put_back.set(
        TRUST_KEY,
        JsonValue::from(json!([project_grant("cargo", &plan.place.root)])),
    );
    put_back.set(RULES, JsonValue::from(json!([rule])));
    assert!(!project_is_trusted(&put_back, "cargo", &plan.place.root));
    assert!(changed_remotely(&put_back, &plan.place.root));
    assert_eq!(auto(&put_back).rule, "trustProject");
    assert!(!rule_is_current(&put_back, &rule));
    let manual = command_verdict(verdict.clone(), &plan, &put_back, Mode::Manual);
    assert_ne!(manual.rule, "commandAllowList");
    // Launch drops them and keeps the notes.
    assert!(forget_stale_grants(&mut put_back));
    assert!(crate::permissions::mode::trusted_projects(&put_back).is_empty());
    assert!(rules(&put_back).is_empty());
    assert!(changed_remotely(&put_back, &plan.place.root));

    // Trusting again after the change counts.
    grant_trust(&mut settings, "cargo", &plan.place.root);
    assert_eq!(auto(&settings).rule, "trustedProject");
}

/// H9 review: Allow once for a project in a subfolder of a workspace folder marks that
/// project as checked, not the workspace folder, so its note goes and the other projects
/// there keep theirs. A note that came only from a saved approval for the workspace folder is
/// looked up there.
#[test]
fn allow_once_clears_the_changed_note_only_for_the_project_it_checked() {
    use crate::permissions::mode::{
        APPROVAL_CHANGED_KEY, RemoteChange, clear_approval_change, command_note,
        forget_trust_after_remote_change, remote_change,
    };
    let root = temp();
    let app = root.0.join("app");
    let lib = root.0.join("lib");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(&lib).unwrap();
    let mut settings = Settings::default();
    forget_trust_after_remote_change(&mut settings, &[root.0.to_str().unwrap().to_owned()]);
    assert_eq!(
        command_note(&settings, &app, &root.0),
        Some((RemoteChange::Changed, app.clone()))
    );
    clear_approval_change(&mut settings, &app);
    assert_eq!(command_note(&settings, &app, &root.0), None);
    assert_eq!(
        command_note(&settings, &lib, &root.0),
        Some((RemoteChange::Changed, lib.clone()))
    );
    assert_eq!(
        remote_change(&settings, &root.0),
        Some(RemoteChange::Changed)
    );

    let mut allowed = Settings::default();
    allowed.set(
        APPROVAL_CHANGED_KEY,
        JsonValue::from(json!([root.0.to_str().unwrap()])),
    );
    assert_eq!(
        command_note(&allowed, &app, &root.0),
        Some((RemoteChange::Allowed, root.0.clone()))
    );
}
