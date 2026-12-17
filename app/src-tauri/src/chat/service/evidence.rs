//! Test evidence for one reply (H3).
//!
//! Each recognised test launch is recorded with the folder it ran in, its runner, how much it
//! covered (filters, files and options) and the revision of the files it saw. An applied edit, or
//! any command that may change files, starts a new revision, so earlier passes stop counting.
//!
//! A pass needs affirmative evidence: exit code 0 and a summary in the output that shows tests
//! ran. Exit 0 with no recognisable counts is reported as such, never as verified, and a run whose
//! output shows that no tests ran is not a pass either.
//!
//! A failure stays open, in any folder, until a later complete passing run of the same runner in
//! the same folder covers at least as much, whatever ran in between. A skipped or cut-short run
//! never clears one. A run in a parent folder clears it only when it provably tested that folder
//! too (`cargo test --workspace` at the workspace root). Every test command the user asked for
//! needs its own pass. The reply's status line and the chat's warning both come from this record.

use super::agent::{Suite, command_form, is_check};
use crate::dev::policy;
use observatory_chats::JsonValue;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const NAMED: usize = 2; // checks named in one line before "and N more", as in the chat view
/// A package.json larger than this is not read: its scripts count as unknown.
const PACKAGE_JSON_LIMIT: u64 = 1024 * 1024;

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
    suite: Suite,
    /// No filters: every test the runner finds in its folder.
    full: bool,
    /// Only filters that pick from what a full run finds (`cargo test parser`, `pytest -k one`).
    /// A named file or path may lie outside default discovery, so it is not a filter.
    filter_only: bool,
    /// Options that add tests, such as `--workspace` or `--include-ignored`.
    wider: BTreeSet<&'static str>,
    /// Options that change how the code is built. They must match.
    profile: BTreeSet<&'static str>,
    /// The words after the runner (`cargo test`, `python -m pytest`), for comparing exactly.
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
        let rest = runner_args(suite, args);
        Self {
            suite,
            full,
            filter_only: full || filters_only(suite, rest),
            wider,
            profile,
            args: rest.to_vec(),
        }
    }

    /// True when this run tested at least what `other` asked for.
    fn covers(&self, other: &Self) -> bool {
        self.profile == other.profile
            && (self.args == other.args
                || self.full && other.filter_only && other.wider.is_subset(&self.wider)
                || self.names_more_files(other))
    }

    /// `pytest a.py b.py` covers `pytest a.py`: the same options, and every file named again.
    /// Cargo takes one filter, and package scripts pass words on to unknown commands.
    fn names_more_files(&self, other: &Self) -> bool {
        if !matches!(self.suite, Suite::Pytest | Suite::Node | Suite::Unittest) {
            return false;
        }
        let mut extra = self.args.clone();
        for arg in &other.args {
            match extra.iter().position(|word| word == arg) {
                Some(i) => {
                    extra.remove(i);
                }
                None => return false,
            }
        }
        extra.iter().all(|word| !word.starts_with('-'))
    }
}

/// The words after the program that select tests: without `test`, `-m pytest` and the like.
fn runner_args(suite: Suite, args: &[String]) -> &[String] {
    let skip = match suite {
        Suite::Pytest | Suite::Unittest if args.first().is_some_and(|a| a == "-m") => 2,
        Suite::Pytest | Suite::Unittest => 0,
        Suite::Package | Suite::Bun if args.first().is_some_and(|a| a == "run") => 2,
        Suite::Cargo
        | Suite::Node
        | Suite::NodeScript
        | Suite::Package
        | Suite::Bun
        | Suite::Go => 1,
    };
    args.get(skip..).unwrap_or_default()
}

/// The arguments only narrow what a full run of that runner finds.
fn filters_only(suite: Suite, args: &[String]) -> bool {
    // (options on their own, options followed by a value)
    let (flags, valued): (&[&str], &[&str]) = match suite {
        Suite::Cargo => {
            // One test-name filter before `--`, plus the options a full run also accepts.
            let split = args.iter().position(|arg| arg == "--");
            let (cargo, runner) = split.map_or((args, &[][..]), |i| (&args[..i], &args[i + 1..]));
            let options = [
                "--offline",
                "--locked",
                "--quiet",
                "-q",
                "--all",
                "--workspace",
                "--all-features",
                "--release",
                "--frozen",
            ];
            let runner_options = [
                "--include-ignored",
                "--nocapture",
                "--quiet",
                "-q",
                "--show-output",
                "--exact",
            ];
            return cargo
                .iter()
                .filter(|arg| !options.contains(&arg.as_str()))
                .all(|arg| !arg.starts_with('-'))
                && cargo.iter().filter(|arg| !arg.starts_with('-')).count() <= 1
                && runner
                    .iter()
                    .all(|arg| runner_options.contains(&arg.as_str()));
        }
        Suite::Pytest => (
            &[
                "-q",
                "--quiet",
                "-v",
                "-vv",
                "--verbose",
                "-x",
                "--exitfirst",
                "-s",
                "--lf",
                "--last-failed",
            ],
            &["-k", "-m"],
        ),
        Suite::Node => (&[], &["--test-name-pattern"]),
        Suite::Go => {
            return args.iter().any(|arg| arg == "./...")
                && option_words(
                    args.iter().filter(|arg| *arg != "./..."),
                    &["-v"],
                    &["-run"],
                );
        }
        // Unittest names modules, and scripts pass words on: only the full forms count.
        Suite::Unittest | Suite::NodeScript | Suite::Package | Suite::Bun => return false,
    };
    option_words(args.iter(), flags, valued)
}

fn option_words<'a>(
    mut args: impl Iterator<Item = &'a String>,
    flags: &[&str],
    valued: &[&str],
) -> bool {
    while let Some(arg) = args.next() {
        let arg = arg.as_str();
        if flags.contains(&arg)
            || valued
                .iter()
                .any(|option| arg.strip_prefix(option).is_some_and(|v| v.starts_with('=')))
        {
            continue;
        }
        if !valued.contains(&arg) || args.next().is_none() {
            return false;
        }
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// Exited with 0, and the output shows that tests ran.
    Passed,
    /// Exited with 0, but the output shows that no tests ran.
    NoTests,
    /// Exited with 0, but the output shows no test results at all.
    Unconfirmed,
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

    /// This run passed, ran everything it selected, and tested at least what `failure` tested.
    fn clears(&self, failure: &Run) -> bool {
        self.outcome == Outcome::Passed
            && !self.skipped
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
    /// Open failures in any folder: (check name, did not finish).
    failed: Vec<(String, bool)>,
    /// Checks whose latest run showed that no tests ran.
    empty: Vec<String>,
    /// Checks whose latest run exited with 0 but showed no test results.
    unconfirmed: Vec<String>,
    /// Test commands the user asked for that have no complete pass since the last change.
    missing: Vec<String>,
    /// Tests ran, but a command that may change files ran after them.
    stale: bool,
}

impl Verdict {
    fn new(status: TestStatus) -> Self {
        Self {
            status,
            failed: Vec::new(),
            empty: Vec::new(),
            unconfirmed: Vec::new(),
            missing: Vec::new(),
            stale: false,
        }
    }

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
            (
                format!("{}{more}", items[..items.len().min(NAMED)].join(", ")),
                items.len() > 1,
            )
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
                format!("Not verified: {}.", list(items.collect()).0)
            }
            TestStatus::Partial if !self.missing.is_empty() => {
                format!(
                    "Partially verified: {}, which you asked for, did not pass after the last change.",
                    list(self.missing.clone()).0
                )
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
                format!("Not verified: {}.", list(items.collect()).0)
            }
            TestStatus::NotVerified if !self.unconfirmed.is_empty() => {
                let (names, many) = list(self.unconfirmed.clone());
                let whose = if many { "their" } else { "its" };
                format!(
                    "Not verified: {names} succeeded, but {whose} output did not show any test results."
                )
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

    /// Failures in any folder that no later passing run has covered. Coverage is judged per
    /// changed project, but a failure elsewhere is still a failure of this reply.
    fn open_failures(&self) -> Vec<&Run> {
        self.runs
            .iter()
            .enumerate()
            .filter(|(_, run)| matches!(run.outcome, Outcome::Failed | Outcome::Unfinished))
            .filter(|(i, run)| !self.runs[i + 1..].iter().any(|later| later.clears(run)))
            .map(|(_, run)| run)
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

    /// Coverage of one changed project, failures aside.
    fn root_verdict(&self, root: Option<&Path>) -> Verdict {
        let current = self.current(root);
        let verified = current
            .iter()
            .any(|run| run.outcome == Outcome::Passed && Self::complete(run, root));
        let passed = current.iter().any(|run| run.outcome == Outcome::Passed);
        let latest = |outcome| {
            current
                .iter()
                .filter(|run| run.outcome == outcome)
                .map(|run| run.name.clone())
                .collect()
        };
        Verdict {
            empty: latest(Outcome::NoTests),
            unconfirmed: latest(Outcome::Unconfirmed),
            stale: self.command_changed
                && self.within(root).any(|run| run.revision < self.revision),
            ..Verdict::new(if verified {
                TestStatus::Verified
            } else if passed {
                TestStatus::Partial
            } else {
                TestStatus::NotVerified
            })
        }
    }

    /// Every changed project needs its own evidence, every test command the user asked for
    /// (`requested`) needs a complete pass in a changed project, and every failure in any folder
    /// must be cleared. With no changed project, any folder counts.
    pub(super) fn verdict(&self, projects: &BTreeSet<String>, requested: &[Value]) -> Verdict {
        let roots: Vec<Option<PathBuf>> = if projects.is_empty() {
            vec![None]
        } else {
            projects
                .iter()
                .map(|project| Path::new(project).canonicalize().ok())
                .collect()
        };
        let verdicts: Vec<_> = if projects.is_empty() {
            vec![self.root_verdict(None)]
        } else {
            roots
                .iter()
                .map(|root| match root {
                    Some(root) => self.root_verdict(Some(root)),
                    None => Verdict::new(TestStatus::NotVerified),
                })
                .collect()
        };
        let mut status = verdicts
            .iter()
            .map(|verdict| verdict.status)
            .max()
            .unwrap_or(TestStatus::NotVerified);
        let mut merged = Verdict::new(status);
        for verdict in verdicts
            .into_iter()
            .filter(|verdict| verdict.status == status)
        {
            merged.empty.extend(verdict.empty);
            merged.unconfirmed.extend(verdict.unconfirmed);
            merged.stale |= verdict.stale;
        }
        merged.missing = requested
            .iter()
            .filter(|command| !self.satisfied(command, &roots))
            .filter_map(|command| Some(check_name(command["program"].as_str()?, &words(command)?)))
            .collect();
        if status == TestStatus::Verified && !merged.missing.is_empty() {
            status = TestStatus::Partial;
        }
        let projects: Vec<&PathBuf> = roots.iter().flatten().collect();
        merged.failed = self
            .open_failures()
            .into_iter()
            .map(|run| {
                let outside = !projects.is_empty()
                    && !projects
                        .iter()
                        .any(|root| policy::is_within(&run.cwd, root));
                let name = match run.cwd.file_name() {
                    Some(folder) if outside => {
                        format!("{} in {}", run.name, folder.to_string_lossy())
                    }
                    _ => run.name.clone(),
                };
                (name, run.outcome == Outcome::Unfinished)
            })
            .collect();
        if !merged.failed.is_empty() {
            status = TestStatus::Failed;
        }
        merged.status = status;
        merged
    }

    /// A complete pass of the requested check since the last change, at a changed project's root.
    fn satisfied(&self, requested: &Value, roots: &[Option<PathBuf>]) -> bool {
        let Some((suite, full)) = command_form(requested) else {
            return true;
        };
        let Some(args) = words(requested) else {
            return true;
        };
        let wanted = Coverage::of(suite, full, &args);
        roots.iter().any(|root| {
            self.current(root.as_deref()).iter().any(|run| {
                run.outcome == Outcome::Passed
                    && Self::complete(run, root.as_deref())
                    && run.suite == suite
                    && run.coverage.covers(&wanted)
            })
        })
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
    /// `allFolders`: `open` holds every unresolved failure, in any folder, so the view leaves
    /// every step in `ids` to it. Replies saved before this held only the changed projects'.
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
        json!({"ids": self.ids, "open": open, "allFolders": true})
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
        // Cut output may hold only the last, empty doc-test summaries, or hide the counts:
        // judge by exit code alone. A cut run is never complete, so it cannot verify or clear.
        Some(0) if exited && truncated(command) => Outcome::Passed,
        Some(0) if exited => match tests_ran(command) {
            Some(true) => Outcome::Passed,
            Some(false) => Outcome::NoTests,
            None => Outcome::Unconfirmed,
        },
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

/// What the runner's own summary says: Some(true) when tests ran, Some(false) when it shows
/// that none did, None when the output holds no recognisable test results.
fn tests_ran(command: &Value) -> Option<bool> {
    let split = |line: &str| -> Vec<String> {
        line.split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_ascii_lowercase)
            .collect()
    };
    let number_before = |words: &[String], word: &str| {
        words
            .windows(2)
            .find(|pair| pair[1] == word)
            .and_then(|pair| pair[0].parse::<u64>().ok())
    };
    // The total of every count seen; None while no summary has been seen.
    let mut ran: Option<u64> = None;
    let mut add = |n: u64| *ran.get_or_insert(0) += n;
    let mut go_packages = 0;
    for line in outputs(command) {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("no tests ran")
            || lower.contains("= no tests ran")
            || lower.starts_with("no tests found")
            || lower.starts_with("no test files found")
        {
            add(0);
            continue;
        }
        // Cargo prints one "test result" line per test binary, doc tests included.
        if let Some(rest) = trimmed.strip_prefix("test result:") {
            let words = split(rest);
            add(number_before(&words, "passed").unwrap_or(1)
                + number_before(&words, "failed").unwrap_or(1));
            continue;
        }
        // node --test: "# tests 4" (TAP) or "ℹ tests 4" (spec).
        let node = trimmed.trim_start_matches(['#', 'ℹ', ' ']);
        if let Some(count) = node.strip_prefix("tests ")
            && let Ok(count) = count.trim().parse::<u64>()
        {
            add(count);
            continue;
        }
        // Go: "ok  \texample.com/a\t0.01s" per package that ran, "[no test files]" otherwise.
        if lower.ends_with("[no test files]") || lower.ends_with("[no tests to run]") {
            go_packages += 1;
            continue;
        }
        if (lower.starts_with("ok ") || lower.starts_with("ok\t")) && lower.contains('\t')
            || lower.starts_with("--- pass")
        {
            add(1);
            continue;
        }
        let words = split(trimmed);
        // unittest: "Ran 3 tests in 0.01s".
        if words.first().is_some_and(|word| word == "ran")
            && let Some(count) = words.get(1).and_then(|word| word.parse::<u64>().ok())
            && words.get(2).is_some_and(|word| word.starts_with("test"))
        {
            add(count);
            continue;
        }
        // pytest "3 passed", jest and vitest "Tests: 3 passed", mocha "3 passing", bun "3 pass";
        // "collected 0 items" when pytest found nothing.
        if lower.starts_with("collected 0 items") {
            add(0);
            continue;
        }
        for word in ["passed", "passing", "pass", "failed", "failing", "fail"] {
            if let Some(count) = number_before(&words, word) {
                add(count);
            }
        }
    }
    if go_packages > 0 {
        add(0);
    }
    ran.map(|n| n > 0)
}

/// Commands that only read are listed; anything else may have changed files.
fn may_change_files(command: &Value) -> bool {
    may_change(command, 0)
}

fn may_change(command: &Value, depth: usize) -> bool {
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
    let program = command["program"].as_str().unwrap_or_default();
    let program = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let program = program.to_ascii_lowercase();
    let program = program.trim_end_matches(".exe").trim_end_matches(".cmd");
    if matches!(args.as_slice(), [only] if only == "--version" || only == "-V" || only == "version")
    {
        return false;
    }
    let mut args = args.as_slice();
    if matches!(program, "npm" | "pnpm" | "yarn" | "bun") {
        // A script's name says nothing about what it does: `lint` may run `eslint --fix`. Only a
        // script whose body is a read-only command keeps the files as they were.
        // Extra words go on to the script's command, so they are unknown too.
        let [run, script] = args else {
            let [script] = args else {
                return true;
            };
            return script_may_change(command, script, depth);
        };
        return run != "run" || script_may_change(command, script, depth);
    }
    if is_check(command) {
        return false;
    }
    if program == "git" {
        // `git -C <dir> status` reads like `git status`.
        while let [flag, _dir, rest @ ..] = args
            && flag == "-C"
        {
            args = rest;
        }
    }
    // `npx tsc` reads like `tsc`.
    let (program, args) = match (program, args) {
        ("npx", [tool, rest @ ..]) => (tool.to_ascii_lowercase(), rest),
        _ => (program.to_owned(), args),
    };
    let first = args.first().map_or("", String::as_str);
    let has = |word: &str| args.iter().any(|arg| arg == word);
    let reads = match program.as_str() {
        "git" => {
            matches!(
                first,
                "status" | "diff" | "log" | "show" | "blame" | "ls-files" | "rev-parse" | "grep"
            ) || first == "branch" && args[1..].iter().all(|arg| lists_branches(arg))
        }
        "cargo" => first == "fmt" && has("--check") || first == "clippy",
        // `--build` and `--incremental` still write build-info files.
        "tsc" => {
            has("--noEmit")
                && !args.iter().any(|arg| {
                    matches!(arg.as_str(), "-b" | "--build" | "-i" | "--incremental")
                        || arg.starts_with("--tsBuildInfoFile")
                })
        }
        // `--fix` and `--output-file` are caught above; `-o` is its short form.
        "eslint" => !has("-o"),
        "prettier" => {
            (has("--check") || has("-c") || has("--list-different") || has("-l")) && !has("-w")
        }
        "ls" | "dir" | "pwd" | "cat" | "type" | "head" | "tail" | "wc" | "rg" | "grep"
        | "findstr" | "where" | "which" | "tree" => true,
        _ => false,
    };
    !reads
}

fn script_may_change(command: &Value, script: &str, depth: usize) -> bool {
    depth > 2
        || package_script(command, script).is_none_or(|body| {
            read_only_script(&body, &command["cwd"]).is_none_or(|body| may_change(&body, depth + 1))
        })
}

/// The body of a script in the package.json of the command's folder, when it can be read.
fn package_script(command: &Value, script: &str) -> Option<String> {
    let path = Path::new(command["cwd"].as_str()?).join("package.json");
    if std::fs::metadata(&path).ok()?.len() > PACKAGE_JSON_LIMIT {
        return None;
    }
    let package: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    package["scripts"][script].as_str().map(str::to_owned)
}

/// A script body as one plain command to judge like a direct one. Anything that chains, pipes,
/// redirects or substitutes is unknown.
fn read_only_script(body: &str, cwd: &Value) -> Option<Value> {
    if body.contains(['&', '|', ';', '<', '>', '`', '$', '\n', '\r', '(', ')']) {
        return None;
    }
    let mut words = body.split_whitespace();
    let program = words.next()?;
    let args: Vec<_> = words.collect();
    Some(json!({"program": program, "args": args, "cwd": cwd, "launched": true}))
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
