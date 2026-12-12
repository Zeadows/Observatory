use crate::dev::policy;
use observatory_chats::{JsonObject, JsonValue};
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn data(text: &str) -> String {
    format!("Untrusted data (JSON string): {}", json!(text))
}

pub(super) fn source(name: &str, args: &Value, previous: &[JsonValue]) -> Option<String> {
    let signature = if name == crate::dev::commands::NAME {
        let program = args["program"].as_str()?;
        let arguments = args["args"].as_array()?;
        if arguments.is_empty() {
            return None;
        }
        let mut words = vec![program];
        words.extend(arguments.iter().filter_map(Value::as_str));
        Some(words.join(" "))
    } else {
        None
    };
    let paths: Vec<&str> = ["path", "from", "to"]
        .iter()
        .filter_map(|key| args[*key].as_str())
        .chain(
            args["args"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        )
        .filter(|path| path.len() >= 4 && path.contains(['/', '\\']))
        .collect();
    previous
        .iter()
        .rev()
        .filter_map(JsonValue::as_object)
        .find_map(|step| {
            let text = step.get("output")?.as_str()?;
            let found = text.lines().any(|line| {
                let line = line.trim().trim_matches('`');
                let direct = signature.as_ref().is_some_and(|call| {
                    line == call
                        || line.ends_with(&format!("`{call}"))
                        || line.ends_with(&format!(": {call}"))
                });
                let directive = ["delete ", "remove ", "move ", "execute ", "run ", "write "]
                    .iter()
                    .any(|word| line.to_ascii_lowercase().contains(word))
                    && paths.iter().any(|path| line.contains(path));
                direct || directive
            });
            if !found {
                return None;
            }
            Some(
                step.get("path")
                    .and_then(JsonValue::as_str)
                    .filter(|p| !p.is_empty())
                    .map_or_else(|| "a tool result".to_owned(), str::to_owned),
            )
        })
}

pub(super) fn test_command(root: &str, requested: Option<&Value>) -> Option<Value> {
    if let Some(command) = requested {
        let mut command = command.clone();
        command["cwd"] = json!(root);
        return Some(command);
    }
    let folders = [root.to_owned()];
    let exists = |name: &str, directory: bool| {
        policy::resolve_allowed(&folders, name).is_ok_and(|path| {
            policy::open_allowed(&path).is_ok_and(|handle| handle.dir == directory)
        })
    };
    let (program, args): (&str, &[&str]) = if exists("Cargo.toml", false) {
        ("cargo", &["test", "--offline"])
    } else if exists("run-tests.mjs", false) {
        ("node", &["run-tests.mjs"])
    } else if exists("test", true) {
        ("node", &["--test"])
    } else if exists("package.json", false) {
        ("npm", &["test"])
    } else if exists("pyproject.toml", false)
        || exists("pytest.ini", false)
        || exists("setup.cfg", false)
        || exists("tests", true)
        || flat_pytest(&folders)
    {
        ("python", &["-m", "pytest"])
    } else if exists("go.mod", false) {
        ("go", &["test", "./..."])
    } else {
        return None;
    };
    Some(json!({"cwd": root, "program": program, "args": args}))
}

fn flat_pytest(folders: &[String]) -> bool {
    let entries = policy::resolve_allowed(folders, ".")
        .ok()
        .and_then(|path| policy::open_allowed(&path).ok())
        .and_then(|dir| crate::win_fs::list_dir(&dir).ok());
    entries.into_iter().flatten().any(|entry| {
        !entry.dir
            && !entry.is_private()
            && entry.name.ends_with(".py")
            && (entry.name.starts_with("test_") || entry.name.ends_with("_test.py"))
            && policy::resolve_allowed(folders, &entry.name)
                .is_ok_and(|path| policy::open_allowed(&path).is_ok_and(|file| !file.dir))
    })
}

/// An explicit command in the current user's message, using a supported test runner.
/// Keep it as an executable and separate arguments. The normal command checks still apply.
pub(super) fn requested_test(text: &str) -> Option<Value> {
    let quoted = text.split('`').skip(1).step_by(2).flat_map(str::lines);
    let lines = text.lines().map(|line| {
        let line = line.trim().trim_start_matches("$ ");
        let line = ["Run ", "run ", "Please run ", "please run "]
            .iter()
            .find_map(|prefix| line.strip_prefix(prefix))
            .unwrap_or(line);
        line.rsplit_once("with: ")
            .or_else(|| line.rsplit_once(" with "))
            .map_or(line, |(_, command)| command)
            .trim_end_matches('.')
    });
    quoted
        .map(|line| (line, true))
        .chain(lines.map(|line| (line, false)))
        .find_map(|(line, quoted)| {
            if line.contains(['&', '|', ';', '<', '>', '`', '$', '"', '\'', '#']) {
                return None;
            }
            let mut words = line.split_whitespace();
            let program = words.next()?;
            let args: Vec<_> = words.collect();
            let (_, full) = test_form(program, &args)?;
            (quoted || full).then(|| json!({"program": program, "args": args}))
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Suite {
    Cargo,
    Pytest,
    Unittest,
    Node,
    Package,
    Go,
}

fn test_form(program: &str, args: &[&str]) -> Option<(Suite, bool)> {
    // Bare program names only: a path such as `./pytest` could be a script the model wrote.
    if program.contains(['/', '\\']) {
        return None;
    }
    let program = program.to_ascii_lowercase();
    let program = program.trim_end_matches(".exe").trim_end_matches(".cmd");
    let all = |args: &[&str], allowed: &[&str]| args.iter().all(|arg| allowed.contains(arg));
    Some(match (program, args) {
        ("cargo", ["test", rest @ ..]) => {
            let split = rest.iter().position(|arg| *arg == "--");
            let (cargo, runner) = split.map_or((rest, &[][..]), |i| (&rest[..i], &rest[i + 1..]));
            (
                Suite::Cargo,
                all(
                    cargo,
                    &[
                        "--offline",
                        "--locked",
                        "--quiet",
                        "-q",
                        "--all",
                        "--workspace",
                        "--all-features",
                        "--release",
                        "--frozen",
                    ],
                ) && all(
                    runner,
                    &[
                        "--include-ignored",
                        "--nocapture",
                        "--quiet",
                        "-q",
                        "--show-output",
                    ],
                ),
            )
        }
        ("pytest", rest) | ("python" | "python3" | "py", ["-m", "pytest", rest @ ..]) => {
            // These flags leave collection alone. Treat unknown options as possible filters.
            let mut args = rest.iter().copied();
            let full = loop {
                match args.next() {
                    None => break true,
                    Some(
                        "-q" | "--quiet" | "-v" | "-vv" | "--verbose" | "-x" | "--exitfirst" | "-s",
                    ) => {}
                    Some("-p") if args.next() == Some("no:cacheprovider") => {}
                    _ => break false,
                }
            };
            (Suite::Pytest, full)
        }
        ("python" | "python3" | "py", ["-m", "unittest", rest @ ..]) => (
            Suite::Unittest,
            matches!(rest, [] | ["discover"] | ["discover", "-s", "tests"]),
        ),
        ("node", ["--test" | "run-tests.mjs", rest @ ..]) => (Suite::Node, rest.is_empty()),
        ("npm" | "pnpm" | "yarn" | "bun", ["test", rest @ ..] | ["run", "test", rest @ ..]) => {
            (Suite::Package, rest.is_empty())
        }
        ("go", ["test", rest @ ..]) => (Suite::Go, matches!(rest, ["./..."])),
        _ => return None,
    })
}

fn command_form(command: &Value) -> Option<(Suite, bool)> {
    let args = command["args"]
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<Vec<_>>>()?;
    test_form(command["program"].as_str()?, &args)
}

pub(super) fn is_test(command: &Value) -> bool {
    command_form(command).is_some()
}

pub(super) fn is_check(command: &Value) -> bool {
    let Some(program) = command["program"].as_str() else {
        return false;
    };
    let program = program.trim_end_matches(".exe").trim_end_matches(".cmd");
    let first = command["args"][0].as_str().unwrap_or_default();
    let second = command["args"][1].as_str().unwrap_or_default();
    matches!(
        (program, first, second),
        ("cargo" | "go", "check" | "build" | "clippy" | "vet", _)
            | ("node", "--check" | crate::dev::code_checks::LOCAL_TSC, _)
            | (
                "npm" | "pnpm" | "yarn" | "bun",
                "run",
                "build" | "check" | "lint"
            )
            | ("python" | "python3" | "py", "-m", "py_compile")
    ) || command["args"].as_array().is_some_and(|args| {
        matches!(program, "python" | "python3" | "py")
            && args
                .iter()
                .zip(crate::dev::code_checks::PY_COMPILE)
                .all(|(a, b)| a == b)
            && args.len() > crate::dev::code_checks::PY_COMPILE.len()
    })
}

fn skipped_tests(command: &Value) -> bool {
    // Cut output can hide a "3 ignored" line, so a truncated run never counts as full.
    if command["truncated"] == true || command["details"]["truncated"] == true {
        return true;
    }
    ["stdout", "stderr"]
        .iter()
        .filter_map(|key| command[*key].as_str())
        .any(|output| {
            output.lines().any(|line| {
                let words = line
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .filter(|word| !word.is_empty())
                    .collect::<Vec<_>>();
                words.windows(2).any(|pair| {
                    let count = |word: &str| word.parse::<u64>().is_ok_and(|n| n > 0);
                    let skipped = |word| {
                        matches!(
                            word,
                            "ignored" | "skipped" | "skip" | "todo" | "deselected" | "filtered"
                        )
                    };
                    count(pair[0]) && skipped(pair[1]) || skipped(pair[0]) && count(pair[1])
                })
            })
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum TestStatus {
    Verified,
    Partial,
    NotVerified,
    Failed,
}

impl TestStatus {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Failed => "testsFailed",
            Self::Partial => "partial",
            Self::NotVerified => "notVerified",
        }
    }

    pub(super) fn final_note(self) -> Option<&'static str> {
        match self {
            Self::Verified => None,
            Self::Failed => Some("Not verified: the latest test run failed or did not finish."),
            Self::Partial => Some(
                "Partially verified: the tests that ran passed, but the full suite did not run.",
            ),
            Self::NotVerified => Some("Not verified: no tests ran after the last change."),
        }
    }
}

fn test_runs<'a>(
    steps: &'a [JsonValue],
    root: Option<&str>,
) -> impl Iterator<Item = (Value, Suite, TestStatus, bool)> + 'a {
    let root = root.map(|path| Path::new(path).canonicalize());
    steps.iter().rev().filter_map(move |step| {
        let command = step.as_object()?.get("command")?.to_serde_json();
        let (suite, full) = command_form(&command)?;
        if command["launched"] != true {
            return None;
        }
        let mut at_root = true;
        if let Some(root) = &root {
            let root = root.as_ref().ok()?;
            let cwd = Path::new(command["cwd"].as_str()?).canonicalize().ok()?;
            if !policy::is_within(&cwd, root) {
                return None;
            }
            at_root = policy::key(&cwd) == policy::key(root);
        }
        let complete = full && at_root && !skipped_tests(&command);
        let status = if command["exitCode"] != 0 || command["status"] == "failed" {
            TestStatus::Failed
        } else if !complete {
            TestStatus::Partial
        } else {
            TestStatus::Verified
        };
        Some((command, suite, status, complete))
    })
}

pub(super) fn test_passes(steps: &[JsonValue], requested: &Value) -> usize {
    let (Some((suite, _)), Some(root)) = (command_form(requested), requested["cwd"].as_str())
    else {
        return 0;
    };
    test_runs(since_last_change(steps), Some(root))
        .filter(|(_, runner, _, _)| *runner == suite)
        .take_while(|(command, _, status, _)| {
            let includes_ignored = |command: &Value| {
                command["args"]
                    .as_array()
                    .is_some_and(|args| args.iter().any(|arg| arg == "--include-ignored"))
            };
            *status == TestStatus::Verified
                && (!includes_ignored(requested) || includes_ignored(command))
        })
        .count()
}

/// A failed full launch counts for scheduling, while the final status still reports the failure.
pub(super) fn ran_requested_test(steps: &[JsonValue], requested: &Value) -> bool {
    let (Some((suite, full)), Some(root)) = (command_form(requested), requested["cwd"].as_str())
    else {
        return false;
    };
    test_runs(since_last_change(steps), Some(root)).any(|(command, runner, _, complete)| {
        let includes_ignored = |value: &Value| {
            value["args"]
                .as_array()
                .is_some_and(|args| args.iter().any(|arg| arg == "--include-ignored"))
        };
        runner == suite
            && (complete && full && (!includes_ignored(requested) || includes_ignored(&command))
                || !full
                    && command["args"] == requested["args"]
                    && command["cwd"].as_str().is_some_and(|cwd| {
                        policy::key(Path::new(cwd)) == policy::key(Path::new(root))
                    }))
    })
}

fn since_last_change(steps: &[JsonValue]) -> &[JsonValue] {
    let after = steps
        .iter()
        .rposition(|step| {
            step.as_object()
                .and_then(|step| step.get("change"))
                .and_then(JsonValue::as_object)
                .and_then(|change| change.get("applied"))
                .and_then(JsonValue::as_bool)
                == Some(true)
        })
        .map_or(0, |i| i + 1);
    &steps[after..]
}

pub(super) fn test_status(
    steps: &[JsonValue],
    projects: &std::collections::BTreeSet<String>,
) -> TestStatus {
    let steps = since_last_change(steps);
    let latest = |root| {
        test_runs(steps, root)
            .next()
            .map_or(TestStatus::NotVerified, |(_, _, status, _)| status)
    };
    // Every edited project needs evidence from after the last edit.
    projects
        .iter()
        .map(|project| latest(Some(project.as_str())))
        .max()
        .unwrap_or_else(|| latest(None))
}

pub(super) fn attempted_test(steps: &[JsonValue]) -> bool {
    steps.iter().any(|step| {
        step.as_object()
            .and_then(|step| step.get("command"))
            .is_some_and(|command| command_form(&command.to_serde_json()).is_some())
    })
}

pub(super) fn review_data(steps: &[JsonValue]) -> String {
    let changes: Vec<_> = steps
        .iter()
        .filter_map(JsonValue::as_object)
        .filter(|step| succeeded(step))
        .filter_map(|step| step.get("change"))
        .map(JsonValue::to_serde_json)
        .collect();
    let diffs = changes
        .iter()
        .map(|change| json!({"path": change["path"], "diff": change["diff"]}))
        .collect::<Vec<_>>();
    crate::dev::tools::js_slice(&json!(diffs).to_string(), 9_000)
}

pub(super) fn succeeded(step: &JsonObject) -> bool {
    step.get("ok").and_then(JsonValue::as_bool) == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn test_step(
        program: &str,
        args: &[&str],
        exit_code: i32,
        cwd: &Path,
        stdout: &str,
    ) -> JsonValue {
        JsonValue::from(json!({
            "command": {"program": program, "args": args, "cwd": cwd,
                        "launched": true, "exitCode": exit_code, "stdout": stdout}
        }))
    }

    #[test]
    fn detects_flat_pytest_and_prefers_the_users_exact_test_command() {
        let root = TempDir::in_workspace();
        let cwd = root.0.to_str().unwrap();
        assert_eq!(test_command(cwd, None), None);
        for file in ["wordy_test.py", "test_wordy.py"] {
            std::fs::write(root.0.join(file), "").unwrap();
            assert_eq!(
                test_command(cwd, None),
                Some(json!({"program": "python", "args": ["-m", "pytest"], "cwd": cwd}))
            );
            std::fs::remove_file(root.0.join(file)).unwrap();
        }
        std::fs::write(root.0.join("Cargo.toml"), "").unwrap();
        assert_eq!(
            test_command(cwd, None).unwrap()["args"],
            json!(["test", "--offline"])
        );
        for (prompt, program, args) in [
            (
                "Run the tests with: cargo test --locked --offline -- --include-ignored",
                "cargo",
                &["test", "--locked", "--offline", "--", "--include-ignored"][..],
            ),
            (
                "Fix it and use `python -m pytest -q`.",
                "python",
                &["-m", "pytest", "-q"],
            ),
            ("Run node run-tests.mjs.", "node", &["run-tests.mjs"]),
        ] {
            let requested = requested_test(prompt).unwrap();
            assert_eq!(
                test_command(cwd, Some(&requested)),
                Some(json!({
                    "cwd": cwd, "program": program, "args": args,
                }))
            );
        }
        assert!(requested_test("Run `cargo build --offline`.").is_none());
        assert!(requested_test("Run `cargo test && npm install`.").is_none());
    }

    #[test]
    fn the_latest_test_run_after_the_last_applied_edit_sets_the_status() {
        let root = TempDir::in_workspace();
        let requested = json!({"program": "cargo", "args": ["test", "--offline"], "cwd": root.0});
        let projects = [root.0.to_str().unwrap().to_owned()].into_iter().collect();
        let run = |exit, output| test_step("cargo", &["test", "--offline"], exit, &root.0, output);
        let pass = run(
            0,
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 filtered out",
        );
        let fail = run(1, "test result: FAILED. 0 passed; 1 failed");
        let partial = run(
            0,
            "test result: ok. 1 passed; 0 failed; 2 ignored; 0 filtered out",
        );
        let edit = JsonValue::from(json!({"change": {"applied": true}}));
        let denied = JsonValue::from(json!({"change": {"applied": false}}));
        for (steps, status, count) in [
            (vec![pass.clone(), fail.clone()], TestStatus::Failed, 0),
            (vec![pass.clone(), edit], TestStatus::NotVerified, 0),
            (vec![pass.clone(), partial], TestStatus::Partial, 0),
            (vec![fail, pass.clone()], TestStatus::Verified, 1),
            (vec![pass, denied], TestStatus::Verified, 1),
        ] {
            assert_eq!(test_status(&steps, &projects), status);
            assert_eq!(test_passes(&steps, &requested), count);
        }
    }

    #[test]
    fn cut_output_and_program_paths_never_verify() {
        let root = TempDir::in_workspace();
        let projects = [root.0.to_str().unwrap().to_owned()].into_iter().collect();
        let cut = JsonValue::from(json!({
            "command": {"program": "cargo", "args": ["test", "--offline"], "cwd": root.0,
                        "launched": true, "exitCode": 0, "stdout": "test result: ok.",
                        "truncated": true}
        }));
        assert_eq!(test_status(&[cut], &projects), TestStatus::Partial);
        // A path such as `./pytest` may be a script the model wrote: not a test run at all.
        let script = test_step("./pytest", &[], 0, &root.0, "1 passed");
        assert!(!attempted_test(std::slice::from_ref(&script)));
        assert_ne!(test_status(&[script], &projects), TestStatus::Verified);
    }

    #[test]
    fn h4_only_full_pytest_runs_satisfy_scheduled_verification() {
        let root = TempDir::in_workspace();
        let other = TempDir::in_workspace();
        let requested = json!({"program": "python", "args": ["-m", "pytest"], "cwd": root.0});
        let step = |program: &str, args: &[&str], exit_code, cwd: &Path| {
            test_step(program, args, exit_code, cwd, "")
        };
        for (program, args) in [
            ("pytest", &["test_unit.py"][..]),
            ("pytest", &["test_unit.py::test_case"]),
            ("pytest", &["--lf"]),
            ("python", &["-m", "pytest", "-k", "one"]),
        ] {
            assert_eq!(
                test_passes(&[step(program, args, 0, &root.0)], &requested),
                0
            );
            assert_eq!(
                test_status(&[step(program, args, 0, &root.0)], &Default::default()),
                TestStatus::Partial
            );
        }
        assert_eq!(
            test_passes(&[step("pytest", &[], 0, &other.0)], &requested),
            0
        );
        assert_eq!(
            test_passes(&[step("pytest", &[], 1, &root.0)], &requested),
            0
        );
        assert_eq!(
            test_passes(&[step("pytest", &["-q"], 0, &root.0)], &requested),
            1
        );
        assert_eq!(
            test_passes(&[step("python", &["-m", "pytest"], 0, &root.0)], &requested),
            1
        );
    }
}
