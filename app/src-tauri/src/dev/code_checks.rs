//! Fast checks selected from the nearest project manifest. Only the caller's standard
//! command path may launch a check, including custom commands supplied in Settings.

use super::{commands, policy};
use observatory_chats::{JsonValue, Settings};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub(crate) const KEY: &str = "workspaceCodeCheck";
pub(super) const LOCAL_TSC: &str = "node_modules/typescript/bin/tsc";
pub(super) const PYTHON_MANIFESTS: &[&str] =
    &["pyproject.toml", "pytest.ini", "setup.cfg", "tox.ini"];
/// `py_compile` without the working folder on `sys.path` (`-P`, Python 3.11+), user site
/// packages (`-s`) or `site` (`-S`). Not `-I`: it would ignore `PYTHONPYCACHEPREFIX`. The
/// command's environment is already cleared to the launcher's short list, so no other
/// `PYTHON*` variable reaches it.
pub(crate) const PY_COMPILE: [&str; 5] = ["-P", "-s", "-S", "-m", "py_compile"];

/// Where `py_compile` writes its bytecode, so nothing lands in (or follows a link out of)
/// a `__pycache__` folder in the user's project. Set as `PYTHONPYCACHEPREFIX` by the launcher.
pub(crate) fn pycache_prefix() -> PathBuf {
    std::env::temp_dir().join("Observatory").join("pycache")
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Setting {
    #[default]
    Automatic,
    Off,
    Custom {
        program: String,
        args: Vec<String>,
    },
}

impl Setting {
    pub(crate) fn read(settings: &Settings) -> Self {
        settings
            .get(KEY)
            .and_then(|value| Self::parse(&value.to_serde_json()).ok())
            .unwrap_or_default()
    }

    pub(crate) fn parse(value: &Value) -> Result<Self, String> {
        if value.is_null() {
            return Ok(Self::Automatic);
        }
        let setting: Self = serde_json::from_value(value.clone()).map_err(
            |_| "Choose Automatic, Off, or a custom code check with a program and arguments.",
        )?;
        if let Self::Custom { program, args } = &setting
            && (program.is_empty()
                || program.len() > 128
                || matches!(program.as_str(), "." | "..")
                || !program
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(&c))
                || !commands::valid_args(args))
        {
            return Err("Enter a program name from PATH and up to 64 separate arguments (2,048 bytes total).".into());
        }
        Ok(setting)
    }
}

pub(super) fn plain_file(root: &Path, path: &Path) -> bool {
    let folders = [root.to_string_lossy().into_owned()];
    path.to_str()
        .and_then(|path| policy::resolve_allowed(&folders, path).ok())
        .and_then(|place| policy::open_allowed(&place).ok())
        .is_some_and(|file| !file.dir && file.links == 1)
}

pub(crate) fn source_file(root: &Path, project: &Path, arg: &str, extensions: &[&str]) -> bool {
    let path = project.join(arg);
    !arg.starts_with('-')
        && policy::is_within(&path, project)
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| extensions.contains(&ext))
        && plain_file(root, &path)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Cargo,
    TypeScript,
    Python,
    JavaScript,
    Unknown,
}

fn manifest(root: &Path, project: &Path, path: &Path) -> Option<Kind> {
    let has = |name: &str| plain_file(root, &project.join(name));
    let ext = path.extension().and_then(|ext| ext.to_str());
    match ext {
        Some("py") if PYTHON_MANIFESTS.iter().copied().any(has) => Some(Kind::Python),
        Some("ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs") if has("tsconfig.json") => {
            Some(Kind::TypeScript)
        }
        Some("js" | "mjs" | "cjs") if has("package.json") => Some(Kind::JavaScript),
        _ if (ext == Some("rs")
            || path.file_name().is_some_and(|name| {
                matches!(name.to_str(), Some("Cargo.toml" | "Cargo.lock"))
            }))
            && has("Cargo.toml") =>
        {
            Some(Kind::Cargo)
        }
        _ => None,
    }
}

pub(crate) struct Check {
    pub project: PathBuf,
    pub command: Option<Value>,
    pub note: &'static str,
}

pub(crate) fn detect(
    setting: &Setting,
    changed: BTreeSet<PathBuf>,
    folders: &[String],
) -> Vec<Check> {
    if matches!(setting, Setting::Off) {
        return Vec::new();
    }
    let mut projects = BTreeMap::<_, Vec<_>>::new();
    for path in changed {
        let Some(root) = folders
            .iter()
            .map(Path::new)
            .filter(|root| policy::is_within(&path, root))
            .max_by_key(|root| root.components().count())
        else {
            continue;
        };
        let closest = path
            .parent()
            .into_iter()
            .flat_map(Path::ancestors)
            .take_while(|dir| policy::is_within(dir, root))
            .find_map(|dir| manifest(root, dir, &path).map(|kind| (dir.to_path_buf(), kind)));
        let (project, kind) = closest.unwrap_or_else(|| {
            let kind = match path.extension().and_then(|ext| ext.to_str()) {
                Some("py") => Kind::Python,
                Some("js" | "mjs" | "cjs") => Kind::JavaScript,
                _ => Kind::Unknown,
            };
            (root.to_path_buf(), kind)
        });
        let kind = if matches!(setting, Setting::Custom { .. }) {
            Kind::Unknown
        } else {
            kind
        };
        projects
            .entry((project, kind))
            .or_default()
            .push((root, path));
    }
    let mut checks = Vec::new();
    for ((project, kind), files) in projects {
        let make = |program: &str, args: &[String]| json!({"program": program, "args": args, "cwd": project});
        let fixed = |program, args: &[&str]| {
            make(
                program,
                &args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
            )
        };
        let mut note = "No supported fast check was found for these changes.";
        let commands = match (setting, kind) {
            (Setting::Custom { program, args }, _) => vec![make(program, args)],
            (_, Kind::Cargo) if plain_file(files[0].0, &project.join("Cargo.lock")) => {
                vec![fixed("cargo", &["check", "--locked", "--offline"])]
            }
            (_, Kind::Cargo) => vec![fixed("cargo", &["check", "--offline"])],
            (_, Kind::TypeScript) if plain_file(files[0].0, &project.join(LOCAL_TSC)) => {
                vec![fixed("node", &[LOCAL_TSC, "--noEmit", "--pretty", "false"])]
            }
            (_, Kind::TypeScript) => {
                note = "TypeScript is listed in this project. Install the project's compiler or choose a custom check.";
                Vec::new()
            }
            (_, Kind::Python | Kind::JavaScript) => {
                let sources = files
                    .iter()
                    .filter(|(root, path)| plain_file(root, path))
                    .filter_map(|(_, path)| path.to_str());
                if kind == Kind::JavaScript {
                    sources
                        .map(|file| fixed("node", &["--check", file]))
                        .collect()
                } else {
                    let mut commands = Vec::new();
                    let base = PY_COMPILE.map(str::to_owned).to_vec();
                    let mut args = base.clone();
                    for file in sources {
                        args.push(file.to_owned());
                        if !super::commands::valid_args(&args) {
                            args.pop();
                            commands.push(make("python", &args));
                            args = base.clone();
                            args.push(file.to_owned());
                        }
                    }
                    if args.len() > base.len() {
                        commands.push(make("python", &args));
                    }
                    commands
                }
            }
            _ => Vec::new(),
        };
        if commands.is_empty() {
            checks.push(Check {
                project,
                command: None,
                note,
            });
        } else {
            checks.extend(commands.into_iter().map(|command| Check {
                project: project.clone(),
                command: Some(command),
                note: "",
            }));
        }
    }
    checks
}

pub(crate) fn public(settings: &Settings) -> Value {
    json!(Setting::read(settings))
}

pub(crate) fn validate(value: &Value) -> Result<JsonValue, String> {
    Ok(json!(Setting::parse(value)?).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use std::fs;

    #[test]
    fn selects_nearest_manifest_and_groups_changed_python_sources() {
        let workspace = TempDir::in_workspace();
        let root = &workspace.0;
        let python = root.join("python");
        let rust = root.join("rust");
        fs::create_dir_all(&python).unwrap();
        fs::create_dir_all(&rust).unwrap();
        for manifest in [
            python.join("pyproject.toml"),
            rust.join("Cargo.toml"),
            rust.join("Cargo.lock"),
        ] {
            fs::write(manifest, "").unwrap();
        }
        let changed = [
            python.join("first.py"),
            python.join("second.py"),
            rust.join("lib.rs"),
        ];
        for file in &changed {
            fs::write(file, "").unwrap();
        }
        let checks = detect(
            &Setting::Automatic,
            changed.into(),
            &[root.to_string_lossy().into_owned()],
        );
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[0].project, python);
        let args = checks[0].command.as_ref().unwrap()["args"]
            .as_array()
            .unwrap();
        assert_eq!(args[..5], PY_COMPILE.map(|arg| json!(arg)));
        assert_eq!(args.len(), 7);
        assert_eq!(checks[1].project, rust);
        assert_eq!(
            checks[1].command.as_ref().unwrap()["args"],
            json!(["check", "--locked", "--offline"])
        );
    }

    /// Auto's project trust covers `node --check` and `py_compile` only for plain source
    /// files inside the project, so a check can't be pointed at anything else.
    #[test]
    fn trusted_check_arguments_must_be_plain_sources_inside_the_project() {
        let workspace = TempDir::in_workspace();
        let root = &workspace.0;
        let project = root.join("web");
        fs::create_dir_all(&project).unwrap();
        fs::write(root.join("outside.js"), "").unwrap();
        fs::write(project.join("app.js"), "").unwrap();
        fs::write(project.join("notes.txt"), "").unwrap();
        fs::write(project.join("tool.py"), "").unwrap();
        fs::create_dir(project.join("folder.js")).unwrap();
        fs::hard_link(project.join("app.js"), project.join("linked.js")).unwrap();
        let js = &["js", "mjs", "cjs"];
        let inside = project.join("tool.py");
        assert!(source_file(root, &project, "tool.py", &["py"]));
        assert!(source_file(
            root,
            &project,
            inside.to_str().unwrap(),
            &["py"]
        ));
        for arg in [
            "../outside.js",
            root.join("outside.js").to_str().unwrap(),
            "-e",
            "--eval=1",
            "notes.txt",
            "missing.js",
            "folder.js",
            "app.js",
            "linked.js",
        ] {
            // app.js and linked.js share a file, so neither is single-link any more.
            assert!(!source_file(root, &project, arg, js), "{arg}");
        }
        assert!(!source_file(root, &project, "tool.py", js));
    }
}
