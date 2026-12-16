//! Test evidence for one reply (H3).
//!
//! Each recognised test launch is recorded with the folder it ran in, its runner, how much it
//! covered (filters and options) and the revision of the files it saw. An applied edit, or any
//! command that may change files, starts a new revision, so earlier passes stop counting.
//! A failure stays open until a later passing run of the same runner in the same folder covers at
//! least as much, whatever ran in between. A run in a parent folder clears it only when it provably
//! tested that folder too (`cargo test --workspace` at the workspace root). Exiting with 0 is not enough: a run whose output shows that no tests
//! ran is not a pass. The reply's status line and the chat's warning both come from this record.

use super::agent::{Suite, command_form, is_check};
use crate::dev::policy;
use observatory_chats::JsonValue;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const NAMED: usize = 2; // checks named in one line before "and N more", as in the chat view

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
}

/// How much one run covered. Two runs are the same check when runner, folder and coverage match.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Coverage {
    /// No filters: every test the runner finds in its folder.
    full: bool,
    /// Options that add tests, such as `--workspace` or `--include-ignored`.
    wider: BTreeSet<&'static str>,
    /// Options that change how the code is built. They must match.
    profile: BTreeSet<&'static str>,
    /// The words after the program, for comparing filtered runs exactly.
    args: Vec<String>,
}

impl Coverage {
    fn of(suite: Suite, full: bool, args: &[String]) -> Self {
        let mut wider = BTreeSet::new();
        let mut profile = BTreeSet::new();
        if suite == Suite::Cargo {
            for arg in args {
                match arg.as_str() {
                    "--all" | "--workspace" => {
                        wider.insert("--workspace");
                    }
                    "--all-features" => {
                        wider.insert("--all-features");
                    }
                    "--include-ignored" => {
                        wider.insert("--include-ignored");
                    }
                    "--release" => {
                        profile.insert("--release");
                    }
                    _ => {}
                }
            }
        }
        Self {
            full,
            wider,
            profile,
            args: args.to_vec(),
        }
    }

    /// True when this run tested at least what `other` asked for.
    fn covers(&self, other: &Self) -> bool {
        self.profile == other.profile
            && if self.full {
                other.wider.is_subset(&self.wider)
            } else {
                self.args == other.args
            }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Passed,
    /// Exited with 0, but the output shows that no tests ran.
    NoTests,
    Failed,
    Unfinished,
}

#[derive(Debug)]
struct Run {
    cwd: PathBuf,
    suite: Suite,
    coverage: Coverage,
    /// Skipped or ignored tests, or output cut short: never the full suite.
    skipped: bool,
    outcome: Outcome,
    revision: usize,
    name: String,
}

impl Run {
    fn same_check(&self, other: &Run) -> bool {
        self.suite == other.suite
            && policy::key(&self.cwd) == policy::key(&other.cwd)
            && self.coverage == other.coverage
    }

    /// This run passed and tested at least what `failure` tested.
    fn clears(&self, failure: &Run) -> bool {
        self.outcome == Outcome::Passed
            && self.suite == failure.suite
            && self.coverage.covers(&failure.coverage)
            && (policy::key(&self.cwd) == policy::key(&failure.cwd) || self.covers_member(failure))
    }

    /// A full `cargo test --workspace` at a workspace root also tests a member folder below it.
    /// Other runners in a parent folder may skip a subfolder (`npm test` in a monorepo, pytest
    /// `testpaths`), so only the same folder clears their failures.
    fn covers_member(&self, failure: &Run) -> bool {
        if !(self.suite == Suite::Cargo
            && self.coverage.full
            && self.coverage.wider.contains("--workspace")
            && policy::is_within(&failure.cwd, &self.cwd))
        {
            return false;
        }
        let manifest = |dir: &Path| std::fs::read_to_string(dir.join("Cargo.toml")).ok();
        let declares_workspace = |text: &str| text.lines().any(|line| line.trim() == "[workspace]");
        // The root must declare a workspace that excludes nothing.
        let Some(root) = manifest(&self.cwd) else {
            return false;
        };
        if !declares_workspace(&root)
            || root
                .lines()
                .any(|line| line.trim_start().starts_with("exclude"))
        {
            return false;
        }
        // No folder between the failure and the root may start a workspace of its own.
        let mut dir = failure.cwd.as_path();
        while policy::key(dir) != policy::key(&self.cwd) {
            if manifest(dir).is_some_and(|text| declares_workspace(&text)) {
                return false;
            }
            match dir.parent() {
                Some(parent) => dir = parent,
                None => return false,
            }
        }
        true
    }
}

/// What the evidence says about the changed projects.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Verdict {
    pub(super) status: TestStatus,
    /// Open failures: (check name, did not finish).
    failed: Vec<(String, bool)>,
    /// Checks whose latest run showed that no tests ran.
    empty: Vec<String>,
    /// Tests ran, but a command that may change files ran after them.
    stale: bool,
}

impl Verdict {
    /// The line added under the reply, or None when verified.
    pub(super) fn note(&self, edited: bool, many_projects: bool) -> Option<String> {
        let list = |items: Vec<String>| {
            let items: Vec<_> = items
                .into_iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let more = if items.len() > NAMED {
                format!(" and {} more", items.len() - NAMED)
            } else {
                String::new()
            };
            format!("{}{more}", items[..items.len().min(NAMED)].join(", "))
        };
        Some(match self.status {
            TestStatus::Verified => return None,
            TestStatus::Failed => {
                let items = self.failed.iter().map(|(name, unfinished)| {
                    let state = if *unfinished {
                        "did not finish"
                    } else {
                        "failed"
                    };
                    format!("{name} {state}")
                });
                format!("Not verified: {}.", list(items.collect()))
            }
            TestStatus::Partial => {
                "Partially verified: the tests that ran passed, but the full suite did not run."
                    .into()
            }
            TestStatus::NotVerified if !self.empty.is_empty() => {
                let items = self
                    .empty
                    .iter()
                    .map(|name| format!("{name} found no tests"));
                format!("Not verified: {}.", list(items.collect()))
            }
            TestStatus::NotVerified if self.stale => {
                "Not verified: a command that may have changed files ran after the tests.".into()
            }
            TestStatus::NotVerified if !edited => {
                "Not verified: no tests ran in this reply.".into()
            }
            TestStatus::NotVerified if many_projects => {
                "Not verified: at least one changed project had no test run after the last edit."
                    .into()
            }
            TestStatus::NotVerified => "Not verified: no tests ran after the last change.".into(),
        })
    }
}

pub(super) struct Evidence {
    runs: Vec<Run>,
    revision: usize,
    /// The current revision began with a command rather than an applied edit.
    command_changed: bool,
    /// Every recognised test step, run or not: the chat view leaves these to this record.
    ids: Vec<String>,
}

impl Evidence {
    pub(super) fn new(steps: &[JsonValue]) -> Self {
        let mut evidence = Self {
            runs: Vec::new(),
            revision: 0,
            command_changed: false,
            ids: Vec::new(),
        };
        for step in steps.iter().filter_map(JsonValue::as_object) {
            let applied = step
                .get("change")
                .and_then(JsonValue::as_object)
                .and_then(|change| change.get("applied"))
                .and_then(JsonValue::as_bool);
            if applied == Some(true) {
                evidence.revision += 1;
                evidence.command_changed = false;
            }
            let Some(command) = step.get("command").map(JsonValue::to_serde_json) else {
                continue;
            };
            if command_form(&command).is_some() {
                if let Some(id) = step.get("id").and_then(JsonValue::as_str) {
                    evidence.ids.push(id.to_owned());
                }
                if let Some(run) = record(&command, evidence.revision) {
                    evidence.runs.push(run);
                }
            } else if may_change_files(&command) {
                evidence.revision += 1;
                evidence.command_changed = true;
            }
        }
        evidence
    }

    fn within<'a>(&'a self, root: Option<&'a Path>) -> impl Iterator<Item = &'a Run> + 'a {
        self.runs
            .iter()
            .filter(move |run| root.is_none_or(|root| policy::is_within(&run.cwd, root)))
    }

    fn at_root(run: &Run, root: Option<&Path>) -> bool {
        root.is_none_or(|root| policy::key(&run.cwd) == policy::key(root))
    }

    fn complete(run: &Run, root: Option<&Path>) -> bool {
        run.coverage.full && !run.skipped && Self::at_root(run, root)
    }

    /// Failures in `root` that no later passing run has covered.
    fn open_failures<'a>(&'a self, root: Option<&'a Path>) -> Vec<&'a Run> {
        let runs: Vec<_> = self.within(root).collect();
        runs.iter()
            .enumerate()
            .filter(|(_, run)| matches!(run.outcome, Outcome::Failed | Outcome::Unfinished))
            .filter(|(i, run)| !runs[i + 1..].iter().any(|later| later.clears(run)))
            .map(|(_, run)| *run)
            .collect()
    }

    /// The latest run of each check since the last change, newest first.
    fn current<'a>(&'a self, root: Option<&'a Path>) -> Vec<&'a Run> {
        let mut latest: Vec<&Run> = Vec::new();
        for run in self
            .within(root)
            .filter(|run| run.revision == self.revision)
        {
            latest.retain(|seen| !seen.same_check(run));
            latest.push(run);
        }
        latest.reverse();
        latest
    }

    fn root_verdict(&self, root: Option<&Path>, requested: Option<&Value>) -> Verdict {
        let failed: Vec<_> = self
            .open_failures(root)
            .into_iter()
            .map(|run| (run.name.clone(), run.outcome == Outcome::Unfinished))
            .collect();
        let current = self.current(root);
        let wanted = requested.and_then(|requested| {
            let (suite, full) = command_form(requested)?;
            Some((suite, Coverage::of(suite, full, &words(requested)?)))
        });
        let verified = current.iter().any(|run| {
            run.outcome == Outcome::Passed
                && Self::complete(run, root)
                && wanted.as_ref().is_none_or(|(suite, coverage)| {
                    run.suite == *suite && run.coverage.covers(coverage)
                })
        });
        let passed = current.iter().any(|run| run.outcome == Outcome::Passed);
        let status = if !failed.is_empty() {
            TestStatus::Failed
        } else if verified {
            TestStatus::Verified
        } else if passed {
            TestStatus::Partial
        } else {
            TestStatus::NotVerified
        };
        Verdict {
            status,
            failed,
            empty: current
                .iter()
                .filter(|run| run.outcome == Outcome::NoTests)
                .map(|run| run.name.clone())
                .collect(),
            stale: self.command_changed
                && self.within(root).any(|run| run.revision < self.revision),
        }
    }

    /// Every changed project needs its own evidence. `requested` is the user's own test command;
    /// it applies only when exactly one project changed.
    pub(super) fn verdict(
        &self,
        projects: &BTreeSet<String>,
        requested: Option<&Value>,
    ) -> Verdict {
        let requested = requested.filter(|_| projects.len() == 1);
        let verdicts: Vec<_> = if projects.is_empty() {
            vec![self.root_verdict(None, None)]
        } else {
            projects
                .iter()
                .map(|project| match Path::new(project).canonicalize() {
                    Ok(root) => {
                        let requested = requested.map(|command| {
                            let mut command = command.clone();
                            command["cwd"] = json!(project);
                            command
                        });
                        self.root_verdict(Some(&root), requested.as_ref())
                    }
                    Err(_) => Verdict {
                        status: TestStatus::NotVerified,
                        failed: Vec::new(),
                        empty: Vec::new(),
                        stale: false,
                    },
                })
                .collect()
        };
        let status = verdicts
            .iter()
            .map(|verdict| verdict.status)
            .max()
            .unwrap_or(TestStatus::NotVerified);
        let mut merged = Verdict {
            status,
            failed: Vec::new(),
            empty: Vec::new(),
            stale: false,
        };
        for verdict in verdicts
            .into_iter()
            .filter(|verdict| verdict.status == status)
        {
            merged.failed.extend(verdict.failed);
            merged.empty.extend(verdict.empty);
            merged.stale |= verdict.stale;
        }
        merged
    }

    /// Passing runs of the requested check since the last change, counted back from the latest.
    /// Repeated identical runs each count. A narrower pass in between neither counts nor stops
    /// the count; anything else of that runner in that folder does.
    pub(super) fn passes(&self, requested: &Value) -> usize {
        let Some((suite, coverage, root)) = Self::requested(requested) else {
            return 0;
        };
        let runs: Vec<_> = self
            .within(Some(&root))
            .filter(|run| {
                run.revision == self.revision
                    && run.suite == suite
                    && Self::at_root(run, Some(&root))
            })
            .collect();
        runs.into_iter()
            .rev()
            .filter(|run| run.outcome != Outcome::Passed || run.coverage.covers(&coverage))
            .take_while(|run| {
                run.outcome == Outcome::Passed
                    && Self::complete(run, Some(&root))
                    && run.coverage.covers(&coverage)
            })
            .count()
    }

    /// The requested check ran since the last change. A failed full launch counts for scheduling,
    /// while the final status still reports the failure.
    pub(super) fn ran(&self, requested: &Value) -> bool {
        let Some((suite, coverage, root)) = Self::requested(requested) else {
            return false;
        };
        self.within(Some(&root))
            .filter(|run| run.revision == self.revision && run.suite == suite)
            .any(|run| {
                if coverage.full {
                    Self::complete(run, Some(&root)) && run.coverage.covers(&coverage)
                } else {
                    run.coverage.args == coverage.args && Self::at_root(run, Some(&root))
                }
            })
    }

    fn requested(requested: &Value) -> Option<(Suite, Coverage, PathBuf)> {
        let (suite, full) = command_form(requested)?;
        let root = Path::new(requested["cwd"].as_str()?).canonicalize().ok()?;
        Some((suite, Coverage::of(suite, full, &words(requested)?), root))
    }

    /// Saved with the reply so the chat view shows the same test outcome as the status line.
    pub(super) fn json(&self, verdict: &Verdict) -> Value {
        let open: Vec<_> = verdict
            .failed
            .iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|(name, unfinished)| {
                json!({"check": name, "state": if *unfinished { "didntFinish" } else { "failed" }})
            })
            .collect();
        json!({"ids": self.ids, "open": open})
    }
}

fn words(command: &Value) -> Option<Vec<String>> {
    command["args"]
        .as_array()?
        .iter()
        .map(|arg| arg.as_str().map(str::to_owned))
        .collect()
}

fn record(command: &Value, revision: usize) -> Option<Run> {
    if command["launched"] != true {
        return None;
    }
    let (suite, full) = command_form(command)?;
    let args = words(command)?;
    let cwd = Path::new(command["cwd"].as_str()?).canonicalize().ok()?;
    let exited = command["status"]
        .as_str()
        .is_none_or(|status| status == "exited");
    let outcome = match command["exitCode"].as_i64() {
        // Cut output may hold only the last, empty doc-test summaries: judge by exit code alone.
        Some(0) if exited && !truncated(command) && ran_no_tests(command) => Outcome::NoTests,
        Some(0) if exited => Outcome::Passed,
        Some(_) if exited => Outcome::Failed,
        _ => Outcome::Unfinished,
    };
    Some(Run {
        name: check_name(command["program"].as_str()?, &args),
        coverage: Coverage::of(suite, full, &args),
        skipped: skipped_tests(command),
        cwd,
        suite,
        outcome,
        revision,
    })
}

/// "cargo test", "npm test", "node --test": the same short names the chat view uses.
fn check_name(program: &str, args: &[String]) -> String {
    let program = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let program = program.to_ascii_lowercase();
    let program = program.trim_end_matches(".exe").trim_end_matches(".cmd");
    let mut words = vec![program.to_owned()];
    if matches!(program, "cargo" | "go" | "npm" | "pnpm" | "yarn" | "bun") && !args.is_empty() {
        let take = if args[0] == "run" { 2 } else { 1 };
        words.extend(args.iter().take(take).cloned());
        return words.join(" ");
    }
    words.extend(args.iter().cloned());
    let line = words.join(" ");
    if line.chars().count() > 60 {
        format!("{}…", line.chars().take(57).collect::<String>())
    } else {
        line
    }
}

fn outputs(command: &Value) -> impl Iterator<Item = &str> {
    ["stdout", "stderr"]
        .into_iter()
        .filter_map(|key| command[key].as_str())
        .flat_map(str::lines)
}

fn truncated(command: &Value) -> bool {
    command["truncated"] == true || command["details"]["truncated"] == true
}

fn skipped_tests(command: &Value) -> bool {
    // Cut output can hide a "3 ignored" line, so a truncated run never counts as full.
    if truncated(command) {
        return true;
    }
    outputs(command).any(|line| {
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
}

/// The runner's own summary shows that nothing ran. Unknown output is not treated as empty.
fn ran_no_tests(command: &Value) -> bool {
    let number_before = |line: &str, word: &str| {
        let words: Vec<_> = line
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        words
            .windows(2)
            .find(|pair| pair[1] == word)
            .and_then(|pair| pair[0].parse::<u64>().ok())
    };
    // Cargo prints one "test result" line per test binary, doc tests included.
    let mut cargo = None;
    let mut go_packages = 0;
    let mut go_ran = false;
    for line in outputs(command) {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = trimmed.strip_prefix("test result:") {
            let ran = number_before(rest, "passed").unwrap_or(1)
                + number_before(rest, "failed").unwrap_or(1);
            *cargo.get_or_insert(0) += ran;
        }
        let node = trimmed.trim_start_matches(['#', 'ℹ', ' ']);
        if node == "tests 0"
            || lower.starts_with("collected 0 items")
            || lower.starts_with("no tests ran")
            || lower.contains("= no tests ran")
            || lower.starts_with("ran 0 tests")
            || lower.starts_with("no tests found")
            || lower.starts_with("no test files found")
        {
            return true;
        }
        if lower.ends_with("[no test files]") || lower.ends_with("[no tests to run]") {
            go_packages += 1;
        } else if matches!(lower.split_whitespace().next(), Some("ok" | "fail" | "---")) {
            go_ran = true;
        }
    }
    cargo == Some(0) || go_packages > 0 && !go_ran
}

/// Commands that only read are listed; anything else may have changed files.
fn may_change_files(command: &Value) -> bool {
    if command["launched"] != true {
        return false;
    }
    let args = words(command).unwrap_or_default();
    if args.iter().any(|arg| {
        arg.starts_with("--fix")
            || arg.starts_with("--output")
            || arg == "--write"
            || arg == "--pre"
    }) {
        return true;
    }
    if is_check(command) {
        return false;
    }
    let program = command["program"].as_str().unwrap_or_default();
    let program = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let program = program.to_ascii_lowercase();
    let program = program.trim_end_matches(".exe").trim_end_matches(".cmd");
    let mut args = args.as_slice();
    if program == "git" {
        // `git -C <dir> status` reads like `git status`.
        while let [flag, _dir, rest @ ..] = args
            && flag == "-C"
        {
            args = rest;
        }
    }
    let first = args.first().map_or("", String::as_str);
    let has = |word: &str| args.iter().any(|arg| arg == word);
    let reads = match program {
        "git" => {
            matches!(
                first,
                "status" | "diff" | "log" | "show" | "blame" | "ls-files" | "rev-parse" | "grep"
            ) || first == "branch" && args[1..].iter().all(|arg| lists_branches(arg))
        }
        "cargo" => first == "fmt" && has("--check") || first == "clippy",
        // `--build` and `--incremental` still write build-info files.
        "tsc" | "npx" => {
            (program == "tsc" || first == "tsc")
                && has("--noEmit")
                && !args.iter().any(|arg| {
                    matches!(arg.as_str(), "-b" | "--build" | "-i" | "--incremental")
                        || arg.starts_with("--tsBuildInfoFile")
                })
        }
        "npm" | "pnpm" | "yarn" | "bun" => {
            let script = if first == "run" {
                args.get(1).map_or("", String::as_str)
            } else {
                first
            };
            matches!(script, "typecheck" | "lint")
        }
        "ls" | "dir" | "pwd" | "cat" | "type" | "head" | "tail" | "wc" | "rg" | "grep"
        | "findstr" | "where" | "which" | "tree" => true,
        _ => {
            matches!(args, [only] if only == "--version" || only == "-V" || only == "version")
        }
    };
    !reads
}

/// Options of `git branch` that only list branches. Any name would create, delete or rename one.
fn lists_branches(arg: &str) -> bool {
    matches!(
        arg,
        "-a" | "--all"
            | "-r"
            | "--remotes"
            | "-l"
            | "--list"
            | "-v"
            | "-vv"
            | "--verbose"
            | "--show-current"
            | "--no-color"
    )
}

#[cfg(test)]
#[path = "evidence_tests.rs"]
mod tests;
