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
//! A failure stays open, in any folder, until a later passing run of the same runner in the same
//! folder covers at least as much, whatever ran in between. Naming files narrows a run that named
//! none, so it never clears that one. Tests filtered out of the selection are judged by the
//! selection itself; ignored or skipped tests only when the failing tests cannot be among them;
//! a cut-short run never clears. Tests the project ignores by design (`#[ignore]`, pytest skip and
//! xfail, node and jest skip and todo, Go SKIP) do not stop a full run from verifying, unless more
//! were skipped than in an earlier full pass of the same check (cosmetic options such as `-q` or
//! `--offline` do not make another check). Plain `go test` lists no skips, so after a failure it
//! verifies only partly. A run in a parent folder clears a failure only when it provably tested
//! that folder too (`cargo test --workspace` at the workspace root). Every test command the user
//! asked for needs a pass of that check or a wider one, in a changed project when there is one.
//! The reply's status line and the chat's warning both come from this record.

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

    /// The same tests whatever the cosmetic or environment options (`-q`, `--offline`,
    /// `--color …`, reporters): those change neither which tests run nor how they are built,
    /// so they cannot start a new baseline of skipped tests.
    fn same_tests(&self, other: &Self) -> bool {
        self.suite == other.suite
            && self.wider == other.wider
            && self.profile == other.profile
            && check_words(self.suite, &self.args) == check_words(other.suite, &other.args)
    }

    /// `pytest a.py b.py` covers `pytest a.py`: the same options, and every file named again.
    /// Only when `other` named files itself: naming files narrows a run that named none
    /// (`pytest a.py` does not cover `pytest`, nor `pytest -k one a.py` cover `pytest -k one`).
    /// Cargo takes one filter, and package scripts pass words on to unknown commands.
    fn names_more_files(&self, other: &Self) -> bool {
        if !matches!(self.suite, Suite::Pytest | Suite::Node | Suite::Unittest)
            || !names_files(self.suite, &other.args)
        {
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

/// The words that pick tests, without options that only change output, caching or the
/// network (`-q`, `-v`, `--offline`, `--locked`, `--color always`, `--tb=short`, `-rA`,
/// reporters). Options that change coverage or the build stay.
fn check_words(suite: Suite, args: &[String]) -> Vec<String> {
    let (flags, valued): (&[&str], &[&str]) = match suite {
        Suite::Cargo => (
            &[
                "-q",
                "--quiet",
                "-v",
                "-vv",
                "--verbose",
                "--offline",
                "--locked",
                "--frozen",
                "--no-fail-fast",
                "--nocapture",
                "--show-output",
            ],
            &["--color", "--format"],
        ),
        Suite::Pytest => (
            &[
                "-q",
                "--quiet",
                "-v",
                "-vv",
                "-vvv",
                "--verbose",
                "-s",
                "--no-header",
                "--no-summary",
            ],
            &["--tb", "--color", "--capture", "--durations", "-r"],
        ),
        Suite::Unittest => (&["-q", "--quiet", "-v", "--verbose"], &[]),
        Suite::Go => (&["-v"], &[]),
        Suite::Node | Suite::NodeScript | Suite::Package | Suite::Bun => (
            &["--verbose", "--silent", "--color", "--no-color"],
            &[
                "--test-reporter",
                "--test-reporter-destination",
                "--reporter",
                "--reporters",
            ],
        ),
    };
    let mut kept = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let word = arg.as_str();
        if flags.contains(&word) {
            continue;
        }
        if let Some(option) = valued.iter().find(|option| {
            word == **option
                || word
                    .strip_prefix(**option)
                    .is_some_and(|rest| rest.starts_with('=') || **option == "-r")
        }) {
            if word == *option {
                args.next();
            }
            continue;
        }
        kept.push(if suite == Suite::Cargo && word == "--all" {
            "--workspace".to_owned()
        } else {
            arg.clone()
        });
    }
    if kept.last().is_some_and(|word| word == "--") {
        kept.pop();
    }
    kept
}

/// Options of pytest that take no value, so a word after them is a file.
const PYTEST_FLAGS: &[&str] = &[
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
];

/// The words name at least one file, folder or module: a word that is not an option and does
/// not follow an option that may take a value (`-k one` names none).
fn names_files(suite: Suite, args: &[String]) -> bool {
    let flags: &[&str] = if suite == Suite::Pytest {
        PYTEST_FLAGS
    } else {
        &[]
    };
    let mut after_option = false;
    for arg in args {
        if arg.starts_with('-') {
            after_option = !flags.contains(&arg.as_str()) && !arg.contains('=');
        } else if after_option {
            after_option = false;
        } else {
            return true;
        }
    }
    false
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
        Suite::Pytest => (PYTEST_FLAGS, &["-k", "-m"]),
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
    /// Output cut short: it can hide failures' names and skip counts, so it never verifies or
    /// clears a failure.
    cut: bool,
    /// The runner left tests out of its selection (cargo "N filtered out", pytest "N
    /// deselected"). Coverage already says what was selected, so this only stops a run
    /// without filters from counting as the full suite.
    filtered: bool,
    /// Tests ignored or skipped inside the selection, from the runner's summary. None when not
    /// known: cut or unfinished output, no summary, or a skip the summary did not count.
    ignored: Option<u64>,
    /// No test results at all: the build or collection failed before any test ran.
    no_results: bool,
    /// Plain `go test` lists no passing or skipped tests, so a test skipped since a failure
    /// cannot be seen: only `go test -v` shows each one.
    skips_hidden: bool,
    names: Names,
    /// Cargo's test binaries in the order they ran, when every one showed its counts.
    binaries: Option<Vec<Binary>>,
    outcome: Outcome,
    revision: usize,
    /// Position in the reply's runs.
    index: usize,
    name: String,
}

/// One cargo test binary's summary: `running N tests` … `test result: …`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Binary {
    /// Its `Running …` or `Doc-tests …` line; `cargo test -q` prints none.
    label: Option<String>,
    total: u64,
    ignored: u64,
    failed: bool,
}

/// Test names the output lists (cargo `test a::b ... ok`, pytest `FAILED t.py::test_x`).
#[derive(Debug, Default)]
struct Names {
    failed: BTreeSet<String>,
    passed: BTreeSet<String>,
    ignored: BTreeSet<String>,
}

impl Run {
    /// The same tests in the same folder, whatever the cosmetic options (`Coverage::same_tests`).
    fn same_check(&self, other: &Run) -> bool {
        self.suite == other.suite
            && policy::key(&self.cwd) == policy::key(&other.cwd)
            && self.coverage.same_tests(&other.coverage)
    }

    /// This pass clears `failure` without showing whether the failing tests were skipped
    /// instead: plain `go test` after tests failed, unless it names them as passed.
    fn hides_skips_of(&self, failure: &Run) -> bool {
        let failing = &failure.names.failed;
        self.skips_hidden
            && !failure.no_results
            && (failing.is_empty() || !failing.is_subset(&self.names.passed))
    }

    /// This run passed, was not cut short, tested at least what `failure` tested, and did not
    /// skip tests that could be the ones that failed. `earlier` holds the runs before `failure`.
    fn clears(&self, failure: &Run, earlier: &[Run]) -> bool {
        self.outcome == Outcome::Passed
            && !self.cut
            && self.suite == failure.suite
            && self.coverage.covers(&failure.coverage)
            && self.tested_folder(&failure.cwd)
            && self.skips_allowed(failure, earlier)
    }

    /// A pass with ignored tests clears a failure only when the failing tests cannot be among
    /// them: no more ignored than the failure showed, or than a complete pass of this same check
    /// on the same files as the failure (before it), the failure ran no tests (a build error),
    /// or the output names the failing tests as passed or lists every ignored test and none of
    /// them failed. A pass on other files is no baseline: a test ignored then and run since says
    /// nothing about the failing one.
    fn skips_allowed(&self, failure: &Run, earlier: &[Run]) -> bool {
        let failing = &failure.names.failed;
        let named_passed = !failing.is_empty() && failing.is_subset(&self.names.passed);
        let Some(ignored) = self.ignored else {
            return named_passed;
        };
        let at_most = |run: &Run| run.ignored.is_some_and(|seen| ignored <= seen);
        ignored == 0
            || at_most(failure)
            || earlier.iter().any(|run| {
                run.same_check(self)
                    && run.revision == failure.revision
                    && run.outcome == Outcome::Passed
                    && !run.cut
                    && !run.filtered
                    && at_most(run)
            })
            || failure.outcome == Outcome::Failed && failure.no_results && !failure.cut
            || named_passed
            || !failing.is_empty()
                && self.names.ignored.len() as u64 == ignored
                && failing.is_disjoint(&self.names.ignored)
            || self.same_binaries_ignoring_no_more(failure)
    }

    /// Cargo stops at the first failing test binary, so a failure can show fewer ignored tests
    /// than a full pass. The failing tests were in the binaries the failure ran; when each of those
    /// ran again here, in the same order, with the same number of tests and no more ignored, none
    /// of the failing tests can be among this run's ignored ones. Binaries are matched by their
    /// `Running` lines when both runs print them, otherwise by position (`cargo test -q`).
    fn same_binaries_ignoring_no_more(&self, failure: &Run) -> bool {
        let (Some(failed), Some(again)) = (&failure.binaries, &self.binaries) else {
            return false;
        };
        failure.suite == Suite::Cargo
            && failure.outcome == Outcome::Failed
            && !failure.cut
            && failed.iter().any(|binary| binary.failed)
            && again.len() >= failed.len()
            && failed.iter().zip(again).all(|(before, now)| {
                before.total == now.total
                    && now.ignored <= before.ignored
                    && (before.label.is_none() || now.label.is_none() || before.label == now.label)
            })
    }

    /// This run tested `folder`: it ran there, or it is a whole workspace run above it.
    fn tested_folder(&self, folder: &Path) -> bool {
        policy::key(&self.cwd) == policy::key(folder) || self.covers_member(folder)
    }

    /// A full `cargo test --workspace` at a workspace root also tests a member folder below it.
    /// Other runners in a parent folder may skip a subfolder (`npm test` in a monorepo, pytest
    /// `testpaths`), so only the same folder clears their failures.
    fn covers_member(&self, member: &Path) -> bool {
        if !(self.suite == Suite::Cargo
            && self.coverage.full
            && self.coverage.wider.contains("--workspace")
            && policy::is_within(member, &self.cwd))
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
        // No folder between the member and the root may start a workspace of its own.
        let mut dir = member;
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
    /// Tests the verifying runs ignored by design: "Verified (1 ignored)".
    pub(super) ignored: u64,
    /// A full pass skipped this many more tests than an earlier full pass of the same check.
    more_skipped: u64,
    /// A failure was cleared only by plain `go test`, which does not list skipped tests.
    skips_hidden: bool,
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
            ignored: 0,
            more_skipped: 0,
            skips_hidden: false,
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
            TestStatus::Partial if self.skips_hidden => {
                "Partially verified: go test doesn't list skipped tests; run go test -v ./... to \
                 confirm."
                    .into()
            }
            TestStatus::Partial if self.more_skipped > 0 => {
                let tests = if self.more_skipped == 1 {
                    "test was"
                } else {
                    "tests were"
                };
                format!(
                    "Partially verified: the tests passed, but {} more {tests} skipped than before.",
                    self.more_skipped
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    Passed,
    /// It passed, but tests were left out, or this many more skipped than before.
    Skipped(u64),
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
                if let Some(run) = record(&command, evidence.revision, evidence.runs.len()) {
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

    /// The full suite ran: no filters, nothing filtered out, output not cut, and every skip
    /// counted by the runner's summary (tests ignored by design, shown with the result).
    fn complete(run: &Run, root: Option<&Path>) -> bool {
        run.coverage.full
            && !run.cut
            && !run.filtered
            && run.ignored.is_some()
            && Self::at_root(run, root)
    }

    /// How many more tests this pass skipped than the fewest an earlier full pass of the same
    /// check skipped: a newly ignored test. Failed runs are no baseline, as they may stop early.
    fn more_skipped(&self, run: &Run) -> u64 {
        let Some(ignored) = run.ignored else {
            return 0;
        };
        self.runs[..run.index]
            .iter()
            .filter(|earlier| {
                earlier.same_check(run)
                    && earlier.outcome == Outcome::Passed
                    && !earlier.cut
                    && !earlier.filtered
            })
            .filter_map(|earlier| earlier.ignored)
            .min()
            .map_or(0, |least| ignored.saturating_sub(least))
    }

    /// Failures in any folder that no later passing run has covered. Coverage is judged per
    /// changed project, but a failure elsewhere is still a failure of this reply.
    fn open_failures(&self) -> Vec<&Run> {
        self.failures()
            .filter(|(i, run)| {
                !self.runs[i + 1..]
                    .iter()
                    .any(|later| later.clears(run, &self.runs[..*i]))
            })
            .map(|(_, run)| run)
            .collect()
    }

    /// A failure cleared only by passes that could not show a skipped failing test.
    fn cleared_unseen(&self) -> bool {
        self.failures().any(|(i, run)| {
            let clearing: Vec<_> = self.runs[i + 1..]
                .iter()
                .filter(|later| later.clears(run, &self.runs[..i]))
                .collect();
            !clearing.is_empty() && clearing.iter().all(|later| later.hides_skips_of(run))
        })
    }

    fn failures(&self) -> impl Iterator<Item = (usize, &Run)> {
        self.runs
            .iter()
            .enumerate()
            .filter(|(_, run)| matches!(run.outcome, Outcome::Failed | Outcome::Unfinished))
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
        let complete: Vec<&Run> = current
            .iter()
            .copied()
            .filter(|run| run.outcome == Outcome::Passed && Self::complete(run, root))
            .collect();
        let verifying: Vec<&Run> = complete
            .iter()
            .copied()
            .filter(|run| self.more_skipped(run) == 0)
            .collect();
        // One clean variant is not enough: any full pass since the last change that skipped
        // more than before keeps the check partial until a rerun of it skips no more.
        let verified = !verifying.is_empty() && verifying.len() == complete.len();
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
            ignored: verifying.iter().filter_map(|run| run.ignored).sum(),
            more_skipped: complete
                .iter()
                .map(|run| self.more_skipped(run))
                .max()
                .unwrap_or(0),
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
            merged.ignored += verdict.ignored;
            merged.more_skipped = merged.more_skipped.max(verdict.more_skipped);
        }
        let mut skipped = false;
        let changed: Vec<&PathBuf> = roots.iter().flatten().collect();
        for command in requested {
            match self.satisfied(command, &changed) {
                Some(Request::Passed) => {}
                Some(Request::Skipped(more)) => {
                    skipped = true;
                    merged.more_skipped = merged.more_skipped.max(more);
                }
                None => merged.missing.extend(
                    words(command)
                        .zip(command["program"].as_str())
                        .map(|(args, program)| check_name(program, &args)),
                ),
            }
        }
        if status == TestStatus::Verified && (skipped || !merged.missing.is_empty()) {
            status = TestStatus::Partial;
        }
        if status == TestStatus::Verified && self.cleared_unseen() {
            status = TestStatus::Partial;
            merged.skips_hidden = true;
        }
        if status != TestStatus::Verified {
            merged.ignored = 0;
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

    /// A pass of the requested check, or a wider one, since the last change, in the folder it
    /// names, else in a changed project (`changed`); any folder only when neither is known.
    /// None when there is no such pass; `Skipped` when every such pass left tests out of a full
    /// run or skipped some the summary did not count, or the latest pass of one such check
    /// skipped more than before, so the request is only partly met.
    fn satisfied(&self, requested: &Value, changed: &[&PathBuf]) -> Option<Request> {
        let (Some((suite, full)), Some(args)) = (command_form(requested), words(requested)) else {
            return Some(Request::Passed);
        };
        let wanted = Coverage::of(suite, full, &args);
        let folders: Vec<PathBuf> = match requested["cwd"].as_str() {
            Some(cwd) => vec![Path::new(cwd).canonicalize().ok()?],
            None => changed.iter().map(|root| (*root).clone()).collect(),
        };
        let mut passes: Vec<&Run> = Vec::new();
        for run in self.runs.iter().filter(|run| {
            run.revision == self.revision
                && run.outcome == Outcome::Passed
                && !run.cut
                && run.suite == suite
                && run.coverage.covers(&wanted)
                && (folders.is_empty() || folders.iter().any(|folder| run.tested_folder(folder)))
        }) {
            // The latest pass of each check decides: an earlier clean one does not hide a later
            // one that skipped more.
            passes.retain(|seen| !seen.same_check(run));
            passes.push(run);
        }
        let more = passes.iter().map(|run| self.more_skipped(run)).max()?;
        if more == 0
            && passes
                .iter()
                .any(|run| run.ignored.is_some() && !(wanted.full && run.filtered))
        {
            Some(Request::Passed)
        } else {
            Some(Request::Skipped(more))
        }
    }

    /// Passing runs of the requested check since the last change, counted back from the latest.
    /// Repeated identical runs each count. A narrower pass in between neither counts nor stops
    /// the count; anything else of that runner in that folder does, a pass that skipped more
    /// tests than before included.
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
                    && self.more_skipped(run) == 0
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
                    // Whatever its outcome, the launch selected everything; tests ignored by
                    // design do not make it narrower.
                    run.coverage.full
                        && !run.cut
                        && !run.filtered
                        && Self::at_root(run, Some(&root))
                        && run.coverage.covers(&coverage)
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
        let mut saved = json!({"ids": self.ids, "open": open, "allFolders": true});
        if verdict.status == TestStatus::Verified && verdict.ignored > 0 {
            saved["ignored"] = json!(verdict.ignored);
        }
        saved
    }
}

fn words(command: &Value) -> Option<Vec<String>> {
    command["args"]
        .as_array()?
        .iter()
        .map(|arg| arg.as_str().map(str::to_owned))
        .collect()
}

fn record(command: &Value, revision: usize, index: usize) -> Option<Run> {
    if command["launched"] != true {
        return None;
    }
    let (suite, full) = command_form(command)?;
    let args = words(command)?;
    let cwd = Path::new(command["cwd"].as_str()?).canonicalize().ok()?;
    let exited = command["status"]
        .as_str()
        .is_none_or(|status| status == "exited");
    let cut = truncated(command);
    let summary = Summary::of(command);
    let outcome = match command["exitCode"].as_i64() {
        // Cut output may hold only the last, empty doc-test summaries, or hide the counts:
        // judge by exit code alone. A cut run is never complete, so it cannot verify or clear.
        Some(0) if exited && cut => Outcome::Passed,
        Some(0) if exited => match summary.ran {
            Some(0) => Outcome::NoTests,
            Some(_) => Outcome::Passed,
            None => Outcome::Unconfirmed,
        },
        Some(_) if exited => Outcome::Failed,
        _ => Outcome::Unfinished,
    };
    // Cut or unfinished output may not show every skip, and a skip mentioned outside the
    // summary leaves the count unknown.
    let ignored = (summary.ran.is_some()
        && !cut
        && outcome != Outcome::Unfinished
        && (summary.ignored > 0 || !summary.mentions_skip))
        .then_some(summary.ignored);
    Some(Run {
        name: check_name(command["program"].as_str()?, &args),
        coverage: Coverage::of(suite, full, &args),
        cut,
        filtered: summary.filtered,
        ignored,
        // Cargo prints a "test result" line for every test binary that ran, so none means the
        // build failed first, unless a binary started (`running N tests`) and then crashed.
        // Go marks packages that did not build. Other runners' output is not that predictable.
        no_results: match suite {
            Suite::Cargo => summary.ran.is_none_or(|n| n == 0) && !summary.started,
            Suite::Go => summary.go_build_failed && !summary.go_tests_failed,
            _ => false,
        },
        skips_hidden: suite == Suite::Go && !summary.go_verbose,
        names: summary.names,
        binaries: (suite == Suite::Cargo && !cut && summary.binaries_counted)
            .then_some(summary.binaries),
        cwd,
        suite,
        outcome,
        revision,
        index,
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

/// Output lines without ANSI colour codes.
fn outputs(command: &Value) -> impl Iterator<Item = String> + '_ {
    ["stdout", "stderr"]
        .into_iter()
        .filter_map(|key| command[key].as_str())
        .flat_map(str::lines)
        .map(strip_ansi)
}

/// Removes colour and cursor codes (`ESC [ … letter`) so summaries match when coloured.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
        } else if chars.clone().next() == Some('[') {
            chars.next();
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    out
}

fn truncated(command: &Value) -> bool {
    command["truncated"] == true || command["details"]["truncated"] == true
}

/// A line that mentions a positive number of skipped or ignored tests, summary or not. Looser
/// than the summary, so a skip the summary parser missed still stops a full-suite claim.
fn mentions_skip(line: &str) -> bool {
    let words = line
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    words.windows(2).any(|pair| {
        let count = |word: &str| word.parse::<u64>().is_ok_and(|n| n > 0);
        let skipped = |word| matches!(word, "ignored" | "skipped" | "skip" | "todo");
        count(pair[0]) && skipped(pair[1]) || skipped(pair[0]) && count(pair[1])
    })
}

/// What the runner's own summary lines say.
#[derive(Debug, Default)]
struct Summary {
    /// Tests that ran: Some(0) when the output shows that none did, None when it holds no
    /// recognisable test results.
    ran: Option<u64>,
    /// Tests ignored or skipped inside the selection.
    ignored: u64,
    /// Tests left out of the selection.
    filtered: bool,
    mentions_skip: bool,
    names: Names,
    /// Cargo test binaries, and whether each `test result` line followed its `running N tests`.
    binaries: Vec<Binary>,
    binaries_counted: bool,
    /// The `Running …` line and test count of the binary whose result is still to come.
    label: Option<String>,
    running: Option<u64>,
    /// A cargo test binary started (`running N tests`), so the build succeeded.
    started: bool,
    /// `go test -v` output: `=== RUN` lines, so passing and skipped tests are listed too.
    go_verbose: bool,
    /// A Go package did not build (`FAIL pkg [build failed]`).
    go_build_failed: bool,
    /// A Go test failed (`--- FAIL: TestX`), or a package failed after it built.
    go_tests_failed: bool,
    /// Go test names waiting for their package's `ok` or `FAIL` line, which comes after them.
    go_pending: Vec<(GoResult, String)>,
}

#[derive(Clone, Copy, Debug)]
enum GoResult {
    Passed,
    Failed,
    Skipped,
}

impl Summary {
    fn of(command: &Value) -> Self {
        let mut summary = Self {
            binaries_counted: true,
            ..Self::default()
        };
        let mut go_packages = 0;
        for line in outputs(command) {
            let line = line.trim();
            summary.mentions_skip |= mentions_skip(line);
            summary.name(line);
            summary.go(line);
            if summary.line(line) {
                go_packages += 1;
            }
        }
        if go_packages > 0 {
            summary.add(0);
        }
        summary.binaries_counted &= summary.running.is_none() && !summary.binaries.is_empty();
        summary
    }

    fn add(&mut self, n: u64) {
        *self.ran.get_or_insert(0) += n;
    }

    /// Reads one summary line. True for a Go package without tests.
    fn line(&mut self, trimmed: &str) -> bool {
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
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("no tests ran")
            || lower.contains("= no tests ran")
            || lower.starts_with("no tests found")
            || lower.starts_with("no test files found")
            || lower.starts_with("collected 0 items")
        {
            self.add(0);
            return false;
        }
        // Cargo prints `Running <target> (<path>)` (not with -q), then `running N tests`, then
        // one "test result" line per test binary, doc tests included.
        if trimmed.starts_with("Running ") && trimmed.ends_with(')')
            || trimmed.starts_with("Doc-tests ")
        {
            // A binary that started but printed no result (it crashed) leaves the list unknown.
            self.binaries_counted &= self.running.is_none();
            self.label = Some(trimmed.to_owned());
            return false;
        }
        if let Some(count) = trimmed
            .strip_prefix("running ")
            .and_then(|rest| rest.strip_suffix(" tests").or(rest.strip_suffix(" test")))
            .and_then(|count| count.parse::<u64>().ok())
        {
            self.binaries_counted &= self.running.is_none();
            self.running = Some(count);
            self.started = true;
            return false;
        }
        if let Some(rest) = trimmed.strip_prefix("test result:") {
            let words = split(rest);
            let ignored = number_before(&words, "ignored").unwrap_or(0);
            self.add(
                number_before(&words, "passed").unwrap_or(1)
                    + number_before(&words, "failed").unwrap_or(1),
            );
            self.ignored += ignored;
            self.filtered |= number_before(&words, "filtered").is_some_and(|n| n > 0);
            let label = self.label.take();
            match self.running.take() {
                Some(total) => self.binaries.push(Binary {
                    label,
                    total,
                    ignored,
                    failed: words.first().is_some_and(|word| word == "failed"),
                }),
                None => self.binaries_counted = false,
            }
            return false;
        }
        // node --test: "# tests 4" (TAP) or "ℹ tests 4" (spec), and its skip and todo counts.
        if let Some(node) = trimmed
            .strip_prefix('#')
            .or_else(|| trimmed.strip_prefix('ℹ'))
        {
            let mut words = node.split_whitespace();
            if let (Some(key), Some(Ok(count)), None) = (
                words.next(),
                words.next().map(str::parse::<u64>),
                words.next(),
            ) {
                match key {
                    "tests" => self.add(count),
                    "skipped" | "todo" => self.ignored += count,
                    _ => {}
                }
                return false;
            }
        }
        // Go: "ok  \texample.com/a\t0.01s" per package that ran, "[no test files]" otherwise.
        if lower.ends_with("[no test files]") || lower.ends_with("[no tests to run]") {
            return true;
        }
        if (lower.starts_with("ok ") || lower.starts_with("ok\t")) && lower.contains('\t')
            || lower.starts_with("--- pass")
        {
            self.add(1);
            return false;
        }
        if lower.starts_with("--- skip") {
            self.ignored += 1;
            return false;
        }
        let words = split(trimmed);
        // unittest and bun: "Ran 3 tests in 0.01s"; unittest then "OK (skipped=1)".
        if words.first().is_some_and(|word| word == "ran")
            && let Some(count) = words.get(1).and_then(|word| word.parse::<u64>().ok())
            && words.get(2).is_some_and(|word| word.starts_with("test"))
        {
            self.add(count);
            return false;
        }
        // "OK (skipped=1, expected failures=1, unexpected successes=1)": tests marked
        // `@expectedFailure` count as ignored by design, so they are shown and compared too.
        if trimmed.starts_with("OK (") || trimmed.starts_with("FAILED (") {
            for key in [
                &["skipped"][..],
                &["expected", "failures"],
                &["unexpected", "successes"],
            ] {
                if let Some(count) = words
                    .windows(key.len() + 1)
                    .find(|run| run[..key.len()].iter().zip(key).all(|(a, b)| a == b))
                    .and_then(|run| run[key.len()].parse::<u64>().ok())
                {
                    self.ignored += count;
                }
            }
            return false;
        }
        if let Some(counts) = count_line(trimmed) {
            for (count, kind) in counts {
                match kind {
                    Count::Ran => self.add(count),
                    Count::Ignored => self.ignored += count,
                    Count::Filtered => self.filtered |= count > 0,
                    Count::Other => {}
                }
            }
        }
        false
    }

    /// Go: `=== RUN TestX`, `--- PASS: TestX (0.00s)` (FAIL, SKIP), then the package line
    /// `ok  \texample.com/a\t0.12s` or `FAIL\texample.com/a\t0.10s`. Names carry the package,
    /// so a test of the same name in another package is not that test. Plain `go test` prints
    /// only failures.
    fn go(&mut self, line: &str) {
        if line.starts_with("=== RUN") {
            self.go_verbose = true;
            return;
        }
        for (prefix, result) in [
            ("--- PASS: ", GoResult::Passed),
            ("--- FAIL: ", GoResult::Failed),
            ("--- SKIP: ", GoResult::Skipped),
        ] {
            if let Some(rest) = line.strip_prefix(prefix) {
                let name = rest.split(" (").next().unwrap_or(rest).trim();
                if matches!(result, GoResult::Failed) {
                    self.go_tests_failed = true;
                }
                self.go_pending.push((result, name.to_owned()));
                return;
            }
        }
        let mut words = line.split_whitespace();
        let (Some(head), Some(package)) = (words.next(), words.next()) else {
            return;
        };
        if !(head == "ok" || head == "FAIL") || !line.contains('\t') {
            return;
        }
        if head == "FAIL" {
            if line.ends_with("[build failed]") || line.ends_with("[setup failed]") {
                self.go_build_failed = true;
            } else {
                self.go_tests_failed = true;
            }
        }
        for (result, name) in std::mem::take(&mut self.go_pending) {
            let set = match result {
                GoResult::Passed => &mut self.names.passed,
                GoResult::Failed => &mut self.names.failed,
                GoResult::Skipped => &mut self.names.ignored,
            };
            set.insert(format!("{package} {name}"));
        }
    }

    /// Test names: cargo `test a::b ... ok` and `---- a::b stdout ----`, pytest
    /// `FAILED t.py::test_x - …` and, verbose, `t.py::test_x PASSED`.
    /// Cargo's names carry the binary's `Running` line when there is one, so a test of the same
    /// name in another crate is not that test.
    fn name(&mut self, line: &str) {
        let names = &mut self.names;
        let cargo = |name: &str| match &self.label {
            Some(binary) => format!("{binary} {name}"),
            None => name.to_owned(),
        };
        if let Some(rest) = line.strip_prefix("test ")
            && let Some((name, result)) = rest.split_once(" ... ")
        {
            let set = match result.split([',', ' ']).next() {
                Some("ok") => &mut names.passed,
                Some("FAILED") => &mut names.failed,
                Some("ignored") => &mut names.ignored,
                _ => return,
            };
            set.insert(cargo(name.trim()));
            return;
        }
        if let Some(name) = line
            .strip_prefix("---- ")
            .and_then(|rest| rest.strip_suffix(" stdout ----"))
        {
            names.failed.insert(cargo(name.trim()));
            return;
        }
        if let Some(rest) = line.strip_prefix("FAILED ") {
            let name = rest.split(" - ").next().unwrap_or(rest).trim();
            if name.contains("::") {
                names.failed.insert(name.to_owned());
            }
            return;
        }
        let mut words = line.split_whitespace();
        if let (Some(name), Some(result)) = (words.next(), words.next())
            && name.contains("::")
        {
            let set = match result {
                "PASSED" => &mut names.passed,
                "FAILED" | "ERROR" => &mut names.failed,
                "SKIPPED" => &mut names.ignored,
                _ => return,
            };
            set.insert(name.to_owned());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Count {
    Ran,
    Ignored,
    Filtered,
    Other,
}

/// A runner's count summary, and nothing else on the line: pytest `=== 3 passed, 1 skipped in
/// 0.1s ===`, jest `Tests: 3 passed, 3 total`, vitest `Tests  3 passed | 1 skipped (4)`, mocha
/// `3 passing (12ms)`, bun `4 pass`, AVA `3 tests passed`, Jasmine `3 specs, 0 failures`.
/// Every piece must be a count and a known word, so "2 passed validation" is not a summary.
fn count_line(line: &str) -> Option<Vec<(u64, Count)>> {
    let mut text = line.trim_matches(|c: char| c == '=' || c == '-' || c.is_whitespace());
    if let Some(rest) = text
        .strip_prefix("Tests:")
        .or_else(|| text.strip_prefix("Tests "))
    {
        text = rest.trim_start();
    }
    if let Some((head, tail)) = text.rsplit_once(" in ")
        && tail.starts_with(|c: char| c.is_ascii_digit())
    {
        text = head;
    }
    if text.ends_with(')')
        && let Some((head, _)) = text.rsplit_once(" (")
    {
        text = head;
    }
    let mut counts = Vec::new();
    let (mut specs, mut pending_specs) = (None, 0);
    for piece in text.split([',', '|']) {
        let mut words = piece.split_whitespace();
        let count = words.next()?.parse::<u64>().ok()?;
        let label = words.collect::<Vec<_>>().join(" ").to_ascii_lowercase();
        // AVA: "3 tests passed", "1 test skipped".
        let word = label
            .strip_prefix("tests ")
            .or_else(|| label.strip_prefix("test "))
            .unwrap_or(&label);
        let kind = match word {
            "passed" | "passing" | "pass" | "failed" | "failing" | "fail" | "xpassed" => Count::Ran,
            // pytest's xfail marks a test the project expects to fail: ignored by design.
            "skipped" | "skip" | "pending" | "todo" | "ignored" | "xfailed" => Count::Ignored,
            "deselected" => Count::Filtered,
            "specs" | "spec" => {
                specs = Some(count);
                continue;
            }
            "pending specs" | "pending spec" => {
                pending_specs += count;
                Count::Ignored
            }
            "total" | "warnings" | "warning" | "errors" | "error" | "rerun" | "failures"
            | "failure" | "known failures" | "known failure" => Count::Other,
            _ => return None,
        };
        counts.push((count, kind));
    }
    // Jasmine's spec count includes pending specs.
    if let Some(specs) = specs {
        counts.push((specs.saturating_sub(pending_specs), Count::Ran));
    }
    counts
        .iter()
        .any(|(_, kind)| *kind != Count::Other)
        .then_some(counts)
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

/// npm runs `pre<name>` and `post<name>` around a script, so each of those must be read-only too.
/// pnpm and Yarn 2+ skip them by default, but a project may turn them on.
fn script_may_change(command: &Value, script: &str, depth: usize) -> bool {
    let Some(scripts) = package_scripts(command).filter(|_| depth <= 2) else {
        return true;
    };
    let body_may_change = |body: &Value| {
        body.as_str().is_none_or(|body| {
            read_only_script(body, &command["cwd"]).is_none_or(|body| may_change(&body, depth + 1))
        })
    };
    let hooks = [format!("pre{script}"), format!("post{script}")];
    body_may_change(&scripts[script])
        || hooks
            .iter()
            .filter_map(|hook| scripts.get(hook))
            .any(body_may_change)
}

/// The scripts in the package.json of the command's folder, when it can be read.
fn package_scripts(command: &Value) -> Option<Value> {
    let path = Path::new(command["cwd"].as_str()?).join("package.json");
    if std::fs::metadata(&path).ok()?.len() > PACKAGE_JSON_LIMIT {
        return None;
    }
    let package: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    package.get("scripts").cloned()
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
