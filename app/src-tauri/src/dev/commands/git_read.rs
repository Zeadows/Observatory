use super::{Plan, policy, safety};
use crate::win_fs;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_ENTRIES: usize = 12_000;
const MAX_PATHS: usize = 160;

pub(super) fn arguments(plan: &Plan) -> Option<Vec<String>> {
    if safety::name(&plan.executable) != "git"
        || !plan.trusted_launcher()
        || policy::key(&plan.place.abs) != policy::key(&plan.place.root)
    {
        return None;
    }
    let words: Vec<_> = plan.args.iter().map(String::as_str).collect();
    let mut args = strings(&[
        "--no-pager",
        "--no-optional-locks",
        "--literal-pathspecs",
        "--git-dir=.git",
        "--work-tree=.",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.untrackedCache=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "color.ui=false",
        "-c",
        "maintenance.auto=false",
        "-c",
        "gc.auto=0",
    ]);
    let needs_paths = match words.as_slice() {
        ["status"] | ["status", "--short"] => {
            args.extend(strings(&[
                "status",
                "--short",
                "--untracked-files=no",
                "--ignore-submodules=all",
                "--",
            ]));
            true
        }
        ["diff"] | ["diff", "--cached"] => {
            args.extend(strings(&[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--ignore-submodules=all",
            ]));
            if words.len() == 2 {
                args.push("--cached".into());
            }
            args.push("--".into());
            true
        }
        ["log"] | ["log", "-n", _] => {
            let count = if let Some(value) = words.get(2) {
                value.parse::<u8>().ok().filter(|n| (1..=100).contains(n))?
            } else {
                20
            };
            args.extend(strings(&[
                "log",
                "--format=oneline",
                "--no-show-signature",
                "-n",
                &count.to_string(),
                "--",
            ]));
            false
        }
        ["show"] | ["show", _] => {
            let object = words.get(1).copied().unwrap_or("HEAD");
            if words.len() == 2
                && (!matches!(object.len(), 40 | 64)
                    || !object.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return None;
            }
            // log only walks commits, including when an explicit object id was given.
            args.extend(strings(&[
                "log",
                "-1",
                "--format=medium",
                "--no-show-signature",
                "--patch",
                "--no-ext-diff",
                "--no-textconv",
                "--ignore-submodules=all",
                object,
                "--",
            ]));
            true
        }
        ["branch"] => {
            args.extend(strings(&["branch", "--list", "--no-color", "--no-column"]));
            false
        }
        _ => return None,
    };
    let root = &plan.place.root;
    let metadata = root.join(".git");
    let meta = fs::symlink_metadata(&metadata).ok()?;
    if !meta.is_dir() || win_fs::is_link(&meta) {
        return None;
    }
    let mut entries = 0;
    check_metadata(&metadata, &mut entries, 0)?;
    if needs_paths {
        let mut paths = Vec::new();
        let folder = [root.to_str()?.to_owned()];
        add_paths(root, root, &folder, &mut paths, &mut entries, 0)?;
        if paths.is_empty() {
            return None;
        }
        paths.sort_unstable();
        args.extend(paths);
    }
    Some(args)
}

pub(super) const ENV: &[(&str, &str)] = &[
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_ATTR_NOSYSTEM", "1"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
];

pub(super) const NULL_FILE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

fn visit(
    directory: &Path,
    entries: &mut usize,
    mut entry: impl FnMut(PathBuf, &mut usize) -> Option<()>,
) -> Option<()> {
    for item in fs::read_dir(directory).ok()? {
        *entries += 1;
        if *entries > MAX_ENTRIES {
            return None;
        }
        entry(item.ok()?.path(), entries)?;
    }
    Some(())
}

fn check_metadata(directory: &Path, entries: &mut usize, depth: usize) -> Option<()> {
    if depth > 24 {
        return None;
    }
    visit(directory, entries, |path, entries| {
        let name = path.file_name()?.to_str()?.to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "alternates"
                | "http-alternates"
                | "config.worktree"
                | "commondir"
                | "gitdir"
                | "attributes"
        ) || name.ends_with(".promisor")
        {
            return None;
        }
        let meta = fs::symlink_metadata(&path).ok()?;
        if win_fs::is_link(&meta) || win_fs::is_offline(&meta) {
            return None;
        }
        if meta.is_dir() {
            return check_metadata(&path, entries, depth + 1);
        }
        if !meta.is_file() {
            return None;
        }
        let opened = win_fs::open_no_follow(&path).ok()?;
        if opened.link || opened.dir || opened.links != 1 {
            return None;
        }
        if name == "config" {
            let mut config = String::new();
            opened.file.take(16_385).read_to_string(&mut config).ok()?;
            if config.len() > 16_384 || !plain_config(&config) {
                return None;
            }
        }
        Some(())
    })
}

fn plain_config(config: &str) -> bool {
    let mut core = false;
    for line in config.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if line.eq_ignore_ascii_case("[core]") {
            core = true;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        if !core
            || !matches!(
                key.trim().to_ascii_lowercase().as_str(),
                "repositoryformatversion"
                    | "filemode"
                    | "bare"
                    | "logallrefupdates"
                    | "symlinks"
                    | "ignorecase"
                    | "precomposeunicode"
            )
        {
            return false;
        }
        if !matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "true" | "false"
        ) {
            return false;
        }
    }
    true
}

fn add_paths(
    directory: &Path,
    root: &Path,
    folders: &[String],
    paths: &mut Vec<String>,
    entries: &mut usize,
    depth: usize,
) -> Option<()> {
    if depth > 24 {
        return None;
    }
    visit(directory, entries, |path, entries| {
        let name = path.file_name()?.to_str()?;
        if name.eq_ignore_ascii_case(".gitattributes") {
            return None;
        }
        if name.starts_with('.') {
            return Some(());
        }
        let checked = match policy::resolve_allowed(folders, path.to_str()?) {
            Ok(checked) => checked,
            Err(_) => return Some(()),
        };
        let meta = fs::symlink_metadata(&checked.abs).ok()?;
        if win_fs::is_link(&meta) || win_fs::is_offline(&meta) {
            return None;
        }
        if meta.is_dir() {
            // Submodules and nested repositories have separate configuration.
            if fs::symlink_metadata(checked.abs.join(".git")).is_ok() {
                return None;
            }
            add_paths(&checked.abs, root, folders, paths, entries, depth + 1)?;
        } else if meta.is_file() {
            let opened = policy::open_allowed(&checked).ok()?;
            if opened.dir || opened.links != 1 || paths.len() >= MAX_PATHS {
                return None;
            }
            paths.push(
                checked
                    .abs
                    .strip_prefix(root)
                    .ok()?
                    .to_str()?
                    .replace('\\', "/"),
            );
        }
        Some(())
    })
}
