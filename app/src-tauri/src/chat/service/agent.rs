use crate::dev::policy;
use observatory_chats::{JsonObject, JsonValue};
use serde_json::{Value, json};

pub(super) fn data(text: &str) -> String {
    format!("Untrusted data (JSON string): {}", json!(text))
}

/// Where the text that asked for this call is, when one of the earlier steps' results or the
/// `context` sent with the question (each text with what it is from) asks for just this.
pub(super) fn source(
    name: &str,
    args: &Value,
    previous: &[JsonValue],
    context: &[(String, String)],
) -> Option<String> {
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
    let asks = |text: &str| {
        text.lines().any(|line| {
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
        })
    };
    previous
        .iter()
        .rev()
        .filter_map(JsonValue::as_object)
        .find_map(|step| {
            if !asks(step.get("output")?.as_str()?) {
                return None;
            }
            Some(
                step.get("path")
                    .and_then(JsonValue::as_str)
                    .filter(|p| !p.is_empty())
                    .map_or_else(|| "a tool result".to_owned(), str::to_owned),
            )
        })
        .or_else(|| {
            context
                .iter()
                .find(|(_, text)| asks(text))
                .map(|(from, _)| from.clone())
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

/// Every explicit command in the current user's message that uses a supported test runner, in
/// order and without repeats. Each is kept as an executable and separate arguments. The normal
/// command checks still apply. The final status needs a pass of each.
pub(super) fn requested_tests(text: &str) -> Vec<Value> {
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
        .filter_map(|(line, quoted)| {
            if line.contains(['&', '|', ';', '<', '>', '`', '$', '"', '\'', '#']) {
                return None;
            }
            let mut words = line.split_whitespace();
            let program = words.next()?;
            let args: Vec<_> = words.collect();
            let (_, full) = test_form(program, &args)?;
            (quoted || full).then(|| json!({"program": program, "args": args}))
        })
        .fold(Vec::new(), |mut found, command| {
            if !found.contains(&command) {
                found.push(command);
            }
            found
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Suite {
    Cargo,
    Pytest,
    Unittest,
    /// `node --test`: Node's own discovery.
    Node,
    /// `node run-tests.mjs`: a project's own script, which may test more or less than discovery.
    NodeScript,
    /// `npm`, `pnpm` or `yarn` running the package's test script.
    Package,
    /// Bun's own test runner: a pass of it says nothing about the npm test script.
    Bun,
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
        ("node", ["--test", rest @ ..]) => (Suite::Node, rest.is_empty()),
        ("node", ["run-tests.mjs", rest @ ..]) => (Suite::NodeScript, rest.is_empty()),
        ("npm" | "pnpm" | "yarn", ["test", rest @ ..] | ["run", "test", rest @ ..]) => {
            (Suite::Package, rest.is_empty())
        }
        ("bun", ["test", rest @ ..] | ["run", "test", rest @ ..]) => (Suite::Bun, rest.is_empty()),
        // `-v` only lists each test, so its SKIP lines show what plain output hides.
        ("go", ["test", rest @ ..]) => (
            Suite::Go,
            matches!(rest, ["./..."] | ["-v", "./..."] | ["./...", "-v"]),
        ),
        _ => return None,
    })
}

pub(super) fn command_form(command: &Value) -> Option<(Suite, bool)> {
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

pub(super) use super::evidence::Evidence;
pub(super) use super::evidence::TestStatus;

/// Passing runs of the requested check since the last change, counted back from the latest.
pub(super) fn test_passes(steps: &[JsonValue], requested: &Value) -> usize {
    Evidence::new(steps).passes(requested)
}

/// A failed full launch counts for scheduling, while the final status still reports the failure.
pub(super) fn ran_requested_test(steps: &[JsonValue], requested: &Value) -> bool {
    Evidence::new(steps).ran(requested)
}

pub(super) fn test_status(
    steps: &[JsonValue],
    projects: &std::collections::BTreeSet<String>,
) -> TestStatus {
    Evidence::new(steps).verdict(projects, &[]).status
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
    use std::path::Path;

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
            let requested = requested_tests(prompt).remove(0);
            assert_eq!(
                test_command(cwd, Some(&requested)),
                Some(json!({
                    "cwd": cwd, "program": program, "args": args,
                }))
            );
        }
        assert!(requested_tests("Run `cargo build --offline`.").is_empty());
        assert!(requested_tests("Run `cargo test && npm install`.").is_empty());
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
        // Cut output with no pass counts left in it shows no passing test at all.
        assert_eq!(test_status(&[cut], &projects), TestStatus::NotVerified);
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
            test_step(program, args, exit_code, cwd, "3 passed in 0.01s")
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
