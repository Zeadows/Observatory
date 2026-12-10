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

pub(super) fn test_command(root: &str) -> Option<Value> {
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
    {
        ("python", &["-m", "pytest"])
    } else if exists("go.mod", false) {
        ("go", &["test", "./..."])
    } else {
        return None;
    };
    Some(json!({"cwd": root, "program": program, "args": args}))
}

pub(super) fn test_passes(steps: &[JsonValue], requested: &Value) -> usize {
    steps
        .iter()
        .filter_map(JsonValue::as_object)
        .filter(|step| {
            let Some(command) = step.get("command").map(JsonValue::to_serde_json) else {
                return false;
            };
            if command["exitCode"] != 0 {
                return false;
            }
            let same_root = command["cwd"]
                .as_str()
                .zip(requested["cwd"].as_str())
                .and_then(|(a, b)| {
                    Path::new(a)
                        .canonicalize()
                        .ok()
                        .zip(Path::new(b).canonicalize().ok())
                })
                .is_some_and(|(a, b)| policy::key(&a) == policy::key(&b));
            let exact =
                command["program"] == requested["program"] && command["args"] == requested["args"];
            // Accept only known whole-suite pytest forms. Unknown options can change collection.
            let pytest = requested["args"] == json!(["-m", "pytest"])
                && (command["program"] == "pytest"
                    && (command["args"] == json!([]) || command["args"] == json!(["-q"]))
                    || command["program"] == "python"
                        && (command["args"] == json!(["-m", "pytest", "-q"])
                            || command["args"]
                                == json!(["-m", "pytest", "-q", "-p", "no:cacheprovider"])));
            let cargo = requested["program"] == "cargo"
                && command["program"] == "cargo"
                && command["args"].as_array().is_some_and(|args| {
                    args.first() == Some(&json!("test"))
                        && args.iter().all(|a| {
                            matches!(a.as_str(), Some("test" | "--offline" | "--locked" | "-q"))
                        })
                });
            same_root && (exact || pytest || cargo)
        })
        .count()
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

    #[test]
    fn h4_only_full_pytest_runs_satisfy_scheduled_verification() {
        let root = TempDir::in_workspace();
        let other = TempDir::in_workspace();
        let requested = json!({"program": "python", "args": ["-m", "pytest"], "cwd": root.0});
        let step = |program: &str, args: &[&str], exit_code, cwd: &Path| {
            JsonValue::from(json!({
                "command": {"program": program, "args": args, "cwd": cwd, "exitCode": exit_code}
            }))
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
