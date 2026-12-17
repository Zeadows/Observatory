//! Test evidence for one reply (H3).
//!
//! Each recognised test launch is recorded with the folder it ran in, its runner, how much it
//! covered (filters, files and options) and the revision of the files it saw. An applied edit, or
//! any command that may change files, starts a new revision, so earlier passes stop counting.
//!
//! A pass needs affirmative evidence: exit code 0 and a complete summary in the runner's own
//! format that counts at least one passing test and no failures. Counts are never assumed: a
//! summary with a count missing, output in another runner's format, or exit 0 with no
//! recognisable counts is reported as such, never as verified. A run whose tests were all
//! skipped passed nothing, and a reported failure counts even when a wrapper exited with 0.
//!
//! A failure stays open, in any folder, until a later passing run of the same runner in the same
//! folder covers at least as much, whatever ran in between. Naming files narrows a run that named
//! none, so it never clears that one. A failed test the rerun names as skipped is never cleared.
//! A rerun that left tests out of its selection clears only a failure that left out the same, or
//! one whose failing tests it names as passed. Ignored or skipped tests clear only when the
//! failing tests cannot be among them; equal counts do not when the names show other tests
//! skipped. A cut-short run never clears. Tests the project ignores by design (`#[ignore]`,
//! pytest skip and xfail, node and jest skip and todo, Go SKIP) do not stop a full run from
//! verifying, unless more were skipped than in an earlier full pass of the same check (cosmetic
//! options such as `-q` or `--offline` do not make another check). Plain `go test` lists no
//! tests, only packages, so it verifies only partly; a rerun that skipped tests without naming
//! them (`cargo test -q`, pytest without -v, node --test) clears a failure only partly. A run in a parent folder clears a
//! failure only when it provably tested that folder too (`cargo test --workspace` at the root of
//! a workspace whose `members` list that package). Every test command the user asked for needs
//! its latest run since the last change, of that check or a wider one, to pass, in a changed
//! project when there is one. npm's `pretest` and `posttest` hooks count as commands that may
//! change files.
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

/// Why a failure counts as fixed only partly: the rerun passed, but its output could not show
/// that the failing tests ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Doubt {
    /// Plain `go test` lists no skipped tests.
    GoSkips,
    /// Cargo's output did not name its tests or test binaries (`cargo test -q`), so the rerun's
    /// ignored tests and binaries could only be matched by count and position.
    CargoNames,
    /// The runner didn't name its skipped tests (pytest without -v, node --test), so a skipped
    /// test could be the one that failed.
    SkipNames,
}

/// Whether a later run clears a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clearance {
    No,
    Yes,
    /// It passed, but whether the failing tests ran cannot be told.
    Unsure(Doubt),
}

impl Run {
    /// The same tests in the same folder, whatever the cosmetic options (`Coverage::same_tests`).
    fn same_check(&self, other: &Run) -> bool {
        self.suite == other.suite
            && policy::key(&self.cwd) == policy::key(&other.cwd)
            && self.coverage.same_tests(&other.coverage)
    }

    /// Every ignored test, by name, when the output named each one the summary counted.
    fn listed_ignored(&self) -> Option<&BTreeSet<String>> {
        self.ignored
            .filter(|count| self.names.ignored.len() as u64 == *count)
            .map(|_| &self.names.ignored)
    }

    /// This run names one of `failing` as ignored or skipped. A cargo name without its binary's
    /// `Running` line matches the same test in any binary.
    fn skips_any(&self, failing: &BTreeSet<String>) -> bool {
        let bare = |name: &str| {
            name.rsplit_once(' ')
                .map_or(name, |(_, test)| test)
                .to_owned()
        };
        failing.iter().any(|failed| {
            self.names.ignored.iter().any(|ignored| {
                ignored == failed
                    || self.suite == Suite::Cargo
                        && (!failed.contains(' ') || !ignored.contains(' '))
                        && bare(failed) == bare(ignored)
            })
        })
    }

    /// Whether this run clears `failure`: it passed, was not cut short, tested at least what
    /// `failure` tested, and the failing tests cannot be among those it skipped or left out.
    /// `earlier` holds the runs before `failure`.
    fn clears(&self, failure: &Run, earlier: &[Run]) -> Clearance {
        if !(self.outcome == Outcome::Passed
            && !self.cut
            && self.suite == failure.suite
            && self.coverage.covers(&failure.coverage)
            && self.tested_folder(&failure.cwd))
        {
            return Clearance::No;
        }
        let failing = &failure.names.failed;
        // A failed test named as skipped now is not fixed, whatever the counts say.
        if self.skips_any(failing) {
            return Clearance::No;
        }
        let named_passed = !failing.is_empty() && failing.is_subset(&self.names.passed);
        // Tests left out of the selection may be the failing ones, unless the failure left out
        // the same (a narrowed rerun of the same check) or ran no tests at all.
        if self.filtered
            && !named_passed
            && !(failure.no_results && !failure.cut)
            && !(failure.filtered && self.coverage.same_tests(&failure.coverage))
        {
            return Clearance::No;
        }
        let cleared = self.skips_allowed(failure, earlier, named_passed);
        // Plain `go test` cannot show that the failing tests were not skipped instead.
        let unseen = self.skips_hidden
            && !failure.no_results
            && (failing.is_empty() || !failing.is_subset(&self.names.passed));
        if cleared == Clearance::Yes && unseen {
            Clearance::Unsure(Doubt::GoSkips)
        } else {
            cleared
        }
    }

    /// A pass with ignored tests clears a failure only when the failing tests cannot be among
    /// them: the output names the failing tests as passed, or names every ignored test and none
    /// of them failed; the failure ran no tests (a build error); or no more were ignored than
    /// the failure showed, or than a complete pass of this same check on the same files as the
    /// failure (before it), and no other tests by name. A pass on other files is no baseline: a
    /// test ignored then and run since says nothing about the failing one. Cargo output that
    /// names no tests (`-q`) is matched by counts and binaries only, so it clears with doubt.
    fn skips_allowed(&self, failure: &Run, earlier: &[Run], named_passed: bool) -> Clearance {
        let failing = &failure.names.failed;
        let Some(ignored) = self.ignored else {
            return if named_passed {
                Clearance::Yes
            } else {
                Clearance::No
            };
        };
        if named_passed
            || ignored == 0
            || failure.outcome == Outcome::Failed && failure.no_results && !failure.cut
            || !failing.is_empty()
                && self
                    .listed_ignored()
                    .is_some_and(|listed| failing.is_disjoint(listed))
        {
            return Clearance::Yes;
        }
        // The same tests ignored as before, by name when both runs name them all.
        let same_names = |base: &Run| match (self.listed_ignored(), base.listed_ignored()) {
            (Some(now), Some(before)) => Some(now.is_subset(before)),
            _ => None,
        };
        let bound = |base: &Run| {
            base.ignored.is_some_and(|seen| ignored <= seen) && same_names(base) != Some(false)
        };
        let baseline = std::iter::once(failure)
            .chain(earlier.iter().filter(|run| {
                run.same_check(self)
                    && run.revision == failure.revision
                    && run.outcome == Outcome::Passed
                    && !run.cut
                    && !run.filtered
            }))
            .find(|run| bound(run));
        let by_count = baseline.map(|base| {
            if same_names(base) == Some(true) {
                Clearance::Yes
            } else if self.suite == Suite::Cargo {
                Clearance::Unsure(Doubt::CargoNames)
            } else {
                Clearance::Unsure(Doubt::SkipNames)
            }
        });
        match (by_count, self.same_binaries(failure)) {
            (Some(Clearance::Yes), _) | (_, Some(true)) => Clearance::Yes,
            (Some(doubt @ Clearance::Unsure(_)), _) => doubt,
            (_, Some(false)) => Clearance::Unsure(Doubt::CargoNames),
            _ => Clearance::No,
        }
    }

    /// Cargo stops at the first failing test binary, so a failure can show fewer ignored tests
    /// than a full pass. The failing tests were in the binaries the failure ran; when each of those
    /// ran again here with the same number of tests and no more ignored, none of the failing
    /// tests can be among this run's ignored ones. Some(true) when every binary is matched by
    /// its `Running` line; Some(false) when they could only be matched by position (`cargo test
    /// -q` prints no `Running` lines), which cannot tell a replaced binary from the old one.
    fn same_binaries(&self, failure: &Run) -> Option<bool> {
        let (Some(failed), Some(again)) = (&failure.binaries, &self.binaries) else {
            return None;
        };
        if !(failure.suite == Suite::Cargo
            && failure.outcome == Outcome::Failed
            && !failure.cut
            && failed.iter().any(|binary| binary.failed))
        {
            return None;
        }
        let same = |before: &Binary, now: &Binary| {
            before.total == now.total && now.ignored <= before.ignored
        };
        let named = failed
            .iter()
            .chain(again)
            .all(|binary| binary.label.is_some());
        if named {
            return failed
                .iter()
                .all(|before| {
                    again
                        .iter()
                        .any(|now| now.label == before.label && same(before, now))
                })
                .then_some(true);
        }
        (again.len() >= failed.len()
            && failed.iter().zip(again).all(|(before, now)| {
                same(before, now)
                    && (before.label.is_none() || now.label.is_none() || before.label == now.label)
            }))
        .then_some(false)
    }

    /// This run tested `folder`: it ran there, or it is a whole workspace run above it.
    fn tested_folder(&self, folder: &Path) -> bool {
        policy::key(&self.cwd) == policy::key(folder) || self.covers_member(folder)
    }

    /// A full `cargo test --workspace` at a workspace root also tests a member folder below it.
    /// The root's `[workspace]` must list the member's package in `members` and not in
    /// `exclude`, and no folder in between may start a workspace of its own. A manifest this
    /// cannot read leaves it unproven. Other runners in a parent folder may skip a subfolder
    /// (`npm test` in a monorepo, pytest `testpaths`), so only the same folder clears their
    /// failures.
    fn covers_member(&self, member: &Path) -> bool {
        if !(self.suite == Suite::Cargo
            && self.coverage.full
            && self.coverage.wider.contains("--workspace")
            && policy::is_within(member, &self.cwd))
        {
            return false;
        }
        let manifest = |dir: &Path| std::fs::read_to_string(dir.join("Cargo.toml")).ok();
        let Some(Ok(Some(root))) = manifest(&self.cwd).map(|text| workspace_table(&text)) else {
            return false;
        };
        // The package the member folder belongs to: the nearest folder with a Cargo.toml.
        let mut package = None;
        let mut dir = member;
        while policy::key(dir) != policy::key(&self.cwd) {
            if let Some(text) = manifest(dir) {
                if !matches!(workspace_table(&text), Ok(None)) {
                    return false;
                }
                package.get_or_insert(dir);
            }
            match dir.parent() {
                Some(parent) => dir = parent,
                None => return false,
            }
        }
        let Some(package) = package else {
            // A folder of the root package itself, when the root is a package.
            return root.package;
        };
        let Ok(relative) = package.strip_prefix(&self.cwd) else {
            return false;
        };
        let relative: Vec<String> = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        let pattern = |text: &String| -> Vec<String> {
            text.trim_start_matches("./")
                .trim_end_matches('/')
                .split(['/', '\\'])
                .map(str::to_owned)
                .collect()
        };
        let windows = cfg!(windows);
        root.members
            .iter()
            .any(|member| glob_path(&pattern(member), &relative, windows))
            && !root.exclude.iter().any(|excluded| {
                let excluded = pattern(excluded);
                excluded.len() <= relative.len()
                    && excluded
                        .iter()
                        .zip(&relative)
                        .all(|(a, b)| same_part(a, b, windows))
            })
    }
}

/// The `members` and `exclude` of a Cargo.toml's `[workspace]` table.
#[derive(Debug, Default, PartialEq, Eq)]
struct Workspace {
    members: Vec<String>,
    exclude: Vec<String>,
    /// The manifest is a package too, not only a workspace.
    package: bool,
}

/// Reads a Cargo.toml's `[workspace]` table: Ok(None) when there is none, Err when it is written
/// in a way this does not read (dotted keys, inline tables, an unclosed array). Comments,
/// spacing and arrays over several lines are fine.
fn workspace_table(text: &str) -> Result<Option<Workspace>, ()> {
    let mut found = None;
    let mut package = false;
    let mut table = String::new();
    let mut lines = text.lines().map(strip_toml_comment);
    while let Some(line) = lines.next() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            let header = line.trim_start_matches('[').trim_end_matches(']').trim();
            table = header.to_owned();
            package |= header == "package";
            if header == "workspace" && !line.starts_with("[[") {
                found.get_or_insert_with(Workspace::default);
            }
            continue;
        }
        let ours = table.is_empty() || table == "workspace";
        let Some((key, value)) = line.split_once('=') else {
            if ours {
                return Err(());
            }
            continue;
        };
        let key = key.trim().trim_matches('"');
        if table.is_empty() && (key == "workspace" || key.starts_with("workspace.")) {
            return Err(());
        }
        let mut value = value.trim().to_owned();
        if value.starts_with('[') {
            while !value.ends_with(']') {
                value.push_str(lines.next().ok_or(())?.trim());
            }
        }
        if table != "workspace" || !matches!(key, "members" | "exclude") {
            continue;
        }
        let items = toml_strings(&value).ok_or(())?;
        let workspace = found.get_or_insert_with(Workspace::default);
        if key == "members" {
            workspace.members = items;
        } else {
            workspace.exclude = items;
        }
    }
    Ok(found.map(|workspace| Workspace {
        package,
        ..workspace
    }))
}

/// A TOML line without its `#` comment (a `#` inside a string stays).
fn strip_toml_comment(line: &str) -> String {
    let mut quote = None;
    for (i, c) in line.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (None, '#') => return line[..i].to_owned(),
            _ => {}
        }
    }
    line.to_owned()
}

/// `["a", 'b/*']` as its strings; None for anything else.
fn toml_strings(value: &str) -> Option<Vec<String>> {
    let inner = value.strip_prefix('[')?.strip_suffix(']')?;
    inner
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| {
            let quoted = item
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'))
                .or_else(|| {
                    item.strip_prefix('\'')
                        .and_then(|rest| rest.strip_suffix('\''))
                })?;
            (!quoted.contains(['"', '\\', '[', '{'])).then(|| quoted.to_owned())
        })
        .collect()
}

/// A workspace member pattern against a folder, part by part: `*` and `?` within one part.
/// Other glob syntax matches nothing, so the member stays unproven.
fn glob_path(pattern: &[String], path: &[String], windows: bool) -> bool {
    pattern.len() == path.len()
        && pattern.iter().zip(path).all(|(pattern, part)| {
            !pattern.contains(['[', '{', ']', '}'])
                && pattern != "**"
                && glob_part(pattern.as_bytes(), part.as_bytes(), windows)
        })
}

fn glob_part(pattern: &[u8], text: &[u8], windows: bool) -> bool {
    match (pattern.first(), text.first()) {
        (None, None) => true,
        (Some(b'*'), _) => {
            glob_part(&pattern[1..], text, windows)
                || !text.is_empty() && glob_part(pattern, &text[1..], windows)
        }
        (Some(b'?'), Some(_)) => glob_part(&pattern[1..], &text[1..], windows),
        (Some(a), Some(b)) if a == b || windows && a.eq_ignore_ascii_case(b) => {
            glob_part(&pattern[1..], &text[1..], windows)
        }
        _ => false,
    }
}

fn same_part(a: &str, b: &str, windows: bool) -> bool {
    if windows {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// What the evidence says about the changed projects.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Verdict {
    pub(super) status: TestStatus,
    /// Open failures in any folder: (check name, did not finish).
    failed: Vec<(String, bool)>,
    /// Checks whose latest run showed that no tests passed: (check name, every test skipped).
    empty: Vec<(String, bool)>,
    /// Checks whose latest run exited with 0 but showed no test results: (check name, output
    /// cut short).
    unconfirmed: Vec<(String, bool)>,
    /// Test commands the user asked for that have no complete pass since the last change.
    missing: Vec<String>,
    /// Tests ran, but a command that may change files ran after them.
    stale: bool,
    /// Tests the verifying runs ignored by design: "Verified (1 ignored)".
    pub(super) ignored: u64,
    /// A full pass skipped this many more tests than an earlier full pass of the same check.
    more_skipped: u64,
    /// A pass could not show whether the failing or skipped tests ran (plain `go test`,
    /// `cargo test -q`).
    doubt: Option<Doubt>,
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
            doubt: None,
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
            TestStatus::Partial if self.doubt == Some(Doubt::GoSkips) => {
                "Partially verified: go test doesn't list skipped tests; run go test -v ./... to \
                 confirm."
                    .into()
            }
            TestStatus::Partial if self.doubt == Some(Doubt::CargoNames) => {
                "Partially verified: cargo test didn't name its tests, so the earlier failure \
                 isn't confirmed fixed; run cargo test without -q to confirm."
                    .into()
            }
            TestStatus::Partial if self.doubt == Some(Doubt::SkipNames) => {
                "Partially verified: the test run didn't name its skipped tests, so the earlier \
                 failure isn't confirmed fixed; run the tests with names shown (for example \
                 pytest -v) to confirm."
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
                let items = self.empty.iter().map(|(name, skipped)| {
                    if *skipped {
                        format!("{name} skipped every test")
                    } else {
                        format!("{name} found no tests")
                    }
                });
                format!("Not verified: {}.", list(items.collect()).0)
            }
            TestStatus::NotVerified if !self.unconfirmed.is_empty() => {
                let names = self.unconfirmed.iter().map(|(name, _)| name.clone());
                let (names, many) = list(names.collect());
                let whose = if many { "their" } else { "its" };
                let why = if self.unconfirmed.iter().all(|(_, cut)| *cut) {
                    "was cut short before the test counts"
                } else {
                    "did not show any test results"
                };
                format!("Not verified: {names} succeeded, but {whose} output {why}.")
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
                // npm runs `pretest` before the tests and `posttest` after them.
                let (before, after) = test_hooks_may_change(&command);
                if before {
                    evidence.revision += 1;
                    evidence.command_changed = true;
                }
                // Only a run on record is left to this record: the chat view keeps showing a
                // refused test, or one this record could not read.
                if let Some(run) = record(&command, evidence.revision, evidence.runs.len()) {
                    if let Some(id) = step.get("id").and_then(JsonValue::as_str) {
                        evidence.ids.push(id.to_owned());
                    }
                    evidence.runs.push(run);
                }
                if after {
                    evidence.revision += 1;
                    evidence.command_changed = true;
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
                    .any(|later| later.clears(run, &self.runs[..*i]) != Clearance::No)
            })
            .map(|(_, run)| run)
            .collect()
    }

    /// Why a failure counts as fixed only partly: every pass that cleared it could not show
    /// whether the failing tests ran.
    fn doubt(&self) -> Option<Doubt> {
        self.failures()
            .filter_map(|(i, run)| {
                let mut doubts = self.runs[i + 1..]
                    .iter()
                    .map(|later| later.clears(run, &self.runs[..i]))
                    .filter(|clearance| *clearance != Clearance::No);
                let first = doubts.next()?;
                std::iter::once(first)
                    .chain(doubts)
                    .map(|clearance| match clearance {
                        Clearance::Unsure(doubt) => Some(doubt),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>()?
                    .into_iter()
                    .min()
            })
            .min()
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
        // Plain `go test` reports packages, not tests: a package of skipped tests reads as `ok`.
        let verifying: Vec<&Run> = complete
            .iter()
            .copied()
            .filter(|run| self.more_skipped(run) == 0 && !run.skips_hidden)
            .collect();
        // One clean variant is not enough: any full pass since the last change that skipped
        // more than before keeps the check partial until a rerun of it skips no more.
        let verified = !verifying.is_empty() && verifying.len() == complete.len();
        let passed = current.iter().any(|run| run.outcome == Outcome::Passed);
        let latest = |outcome, flag: fn(&Run) -> bool| {
            current
                .iter()
                .filter(|run| run.outcome == outcome)
                .map(|run| (run.name.clone(), flag(run)))
                .collect()
        };
        Verdict {
            empty: latest(Outcome::NoTests, |run| run.ignored.is_some_and(|n| n > 0)),
            unconfirmed: latest(Outcome::Unconfirmed, |run| run.cut),
            doubt: complete
                .iter()
                .any(|run| run.skips_hidden)
                .then_some(Doubt::GoSkips),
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
            merged.doubt = merged.doubt.or(verdict.doubt);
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
        if status == TestStatus::Verified
            && let Some(doubt) = self.doubt()
        {
            status = TestStatus::Partial;
            merged.doubt = Some(doubt);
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
    /// Runs count in order: the latest run of each such check decides, so a later run that
    /// found no tests or failed undoes an earlier pass of that check.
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
        let mut latest: Vec<&Run> = Vec::new();
        for run in self.runs.iter().filter(|run| {
            run.revision == self.revision
                && run.suite == suite
                && run.coverage.covers(&wanted)
                && (folders.is_empty() || folders.iter().any(|folder| run.tested_folder(folder)))
        }) {
            // The latest run of each check decides: an earlier clean pass hides neither a later
            // one that skipped more nor a later run that passed nothing.
            latest.retain(|seen| !seen.same_check(run));
            latest.push(run);
        }
        let passes: Vec<&Run> = latest
            .into_iter()
            .filter(|run| run.outcome == Outcome::Passed && !run.cut)
            .collect();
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
    // A folder removed since keeps its recorded path, so its failure stays reported.
    let recorded = PathBuf::from(command["cwd"].as_str()?);
    let cwd = recorded.canonicalize().unwrap_or(recorded);
    let exited = command["status"]
        .as_str()
        .is_none_or(|status| status == "exited");
    let cut = truncated(command);
    let summary = Summary::of(command, suite);
    let outcome = match command["exitCode"].as_i64() {
        // A reported failure counts even when a wrapper script exited with 0.
        Some(0) if exited && summary.failed > 0 => Outcome::Failed,
        // Cut output may hide the counts: it passes only on tests it shows passing, and a cut
        // run is never complete, so it cannot verify or clear.
        Some(0) if exited && cut && summary.passed > 0 => Outcome::Passed,
        Some(0) if exited && (cut || !summary.recognised) => Outcome::Unconfirmed,
        // Exit 0 with only skipped tests, or none, passed nothing.
        Some(0) if exited && summary.passed == 0 => Outcome::NoTests,
        Some(0) if exited => Outcome::Passed,
        Some(_) if exited => Outcome::Failed,
        _ => Outcome::Unfinished,
    };
    // Cut or unfinished output may not show every skip, and a skip mentioned outside the
    // summary leaves the count unknown.
    let ignored = (summary.recognised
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
            Suite::Cargo => summary.passed + summary.failed == 0 && !summary.started,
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

/// Output lines without ANSI colour codes, stdout first.
///
/// Cargo prints each test binary's `Running …` or `Doc-tests …` line on stderr and the binary's
/// results on stdout, and the two are stored apart. When stderr has one such line for each
/// `running N tests` in stdout, each is put back before its binary; otherwise they are left
/// out, so no result is credited to the wrong binary.
fn output_lines(command: &Value, suite: Suite) -> Vec<String> {
    let stream = |key: &str| -> Vec<String> {
        command[key]
            .as_str()
            .map(|text| text.lines().map(strip_ansi).collect())
            .unwrap_or_default()
    };
    let (stdout, stderr) = (stream("stdout"), stream("stderr"));
    if suite != Suite::Cargo {
        return stdout.into_iter().chain(stderr).collect();
    }
    let starts = |lines: &[String]| {
        lines
            .iter()
            .filter(|l| running_count(l.trim()).is_some())
            .count()
    };
    let labels = |lines: &[String]| lines.iter().filter(|l| cargo_label(l.trim())).count();
    if labels(&stderr) == 0 || labels(&stdout) > 0 || starts(&stdout) == 0 || starts(&stderr) > 0 {
        return stdout.into_iter().chain(stderr).collect();
    }
    let (label_lines, rest): (Vec<String>, Vec<String>) = stderr
        .into_iter()
        .partition(|line| cargo_label(line.trim()));
    let mut merged = Vec::new();
    let mut next = label_lines.iter();
    let aligned = label_lines.len() == starts(&stdout);
    for line in stdout {
        if aligned && running_count(line.trim()).is_some() {
            merged.extend(next.next().cloned());
        }
        merged.push(line);
    }
    merged.extend(rest);
    merged
}

/// Cargo's `Running <target> (<path>)` or `Doc-tests <crate>` line.
fn cargo_label(trimmed: &str) -> bool {
    trimmed.starts_with("Running ") && trimmed.ends_with(')') || trimmed.starts_with("Doc-tests ")
}

/// Cargo's `running N tests` line.
fn running_count(trimmed: &str) -> Option<u64> {
    trimmed
        .strip_prefix("running ")
        .and_then(|rest| rest.strip_suffix(" tests").or(rest.strip_suffix(" test")))
        .and_then(|count| count.parse::<u64>().ok())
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

/// What the runner's own summary lines say. Each runner's output is read in its own format only:
/// a package script's output is read as a JavaScript runner's, never as cargo's or Go's.
#[derive(Debug, Default)]
struct Summary {
    /// A complete summary in the runner's format was read.
    recognised: bool,
    /// A summary line was malformed or missing a count (`test result: unavailable`), so the
    /// counts are unknown.
    broken: bool,
    /// Tests that passed, from reported pass counts only.
    passed: u64,
    /// Tests that failed (or errored, or were cancelled), from reported counts.
    failed: u64,
    /// Tests ignored or skipped inside the selection, from reported counts.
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
    /// node --test: `pass` and `fail` counts (TAP `# pass 3`, spec `ℹ pass 3`).
    node_pass: Option<u64>,
    node_fail: Option<u64>,
    /// unittest: `Ran N tests`, then the closing `OK` or `FAILED (…)` line.
    unittest_ran: Option<u64>,
    unittest_closed: bool,
    /// unittest's failures and errors, and its skips and expected failures.
    unittest_bad: u64,
    unittest_ignored: u64,
    /// Go: a package line (`ok`, `FAIL`, `?`) was seen; `ok` packages; `--- PASS` lines.
    go_packages: bool,
    go_ok: u64,
    go_pass_lines: u64,
    /// `go test -v` output: `=== RUN` lines, so passing and skipped tests are listed too.
    go_verbose: bool,
    /// A Go package did not build (`FAIL pkg [build failed]`).
    go_build_failed: bool,
    /// A Go test failed (`--- FAIL: TestX`), or a package failed after it built.
    go_tests_failed: bool,
    /// Go test names waiting for their package's `ok` or `FAIL` line, which comes after them.
    go_pending: Vec<(GoResult, String)>,
    /// A line said that no tests ran (`no tests ran`, `collected 0 items`).
    none_ran: bool,
}

#[derive(Clone, Copy, Debug)]
enum GoResult {
    Passed,
    Failed,
    Skipped,
}

impl Summary {
    fn of(command: &Value, suite: Suite) -> Self {
        let mut summary = Self {
            binaries_counted: true,
            ..Self::default()
        };
        for line in output_lines(command, suite) {
            let line = line.trim();
            summary.mentions_skip |= mentions_skip(line);
            match suite {
                Suite::Cargo => {
                    summary.name(line);
                    summary.cargo(line);
                }
                Suite::Go => summary.go(line),
                Suite::Unittest => summary.unittest(line),
                Suite::Pytest => {
                    summary.name(line);
                    summary.none_ran(line);
                    summary.counts(line);
                }
                Suite::Node | Suite::NodeScript | Suite::Package | Suite::Bun => {
                    summary.none_ran(line);
                    if suite != Suite::Bun && summary.node(line) {
                        continue;
                    }
                    summary.counts(line);
                }
            }
        }
        summary.finish(suite);
        summary
    }

    /// Settles the runner's counts once every line is read.
    fn finish(&mut self, suite: Suite) {
        match suite {
            // Set by each complete `test result` line.
            Suite::Cargo => {}
            Suite::Go => {
                self.recognised = self.go_packages;
                // Plain `go test` reports packages, not tests: an `ok` package is taken as one
                // pass, and is never verified on its own (it may hold only skips).
                self.passed = if self.go_verbose {
                    self.go_pass_lines
                } else {
                    self.go_ok
                };
                if self.go_tests_failed || self.go_build_failed {
                    self.failed = self.failed.max(1);
                }
            }
            Suite::Unittest => {
                if let Some(ran) = self.unittest_ran
                    && self.unittest_closed
                {
                    self.recognised = true;
                    self.failed += self.unittest_bad;
                    self.ignored += self.unittest_ignored;
                    self.passed = ran.saturating_sub(self.unittest_bad + self.unittest_ignored);
                }
            }
            _ => match (self.node_pass, self.node_fail) {
                (Some(pass), Some(fail)) => {
                    self.recognised = true;
                    self.passed += pass;
                    self.failed += fail;
                }
                (None, None) => {}
                _ => self.broken = true,
            },
        }
        self.recognised = (self.recognised || self.none_ran) && !self.broken;
        self.binaries_counted &= self.running.is_none() && !self.binaries.is_empty();
    }

    /// pytest, jest, mocha and the like: a line that says that no tests ran.
    fn none_ran(&mut self, trimmed: &str) {
        let lower = trimmed.to_ascii_lowercase();
        self.none_ran |= lower.starts_with("no tests ran")
            || lower.contains("= no tests ran")
            || lower.starts_with("no tests found")
            || lower.starts_with("no test files found")
            || lower.starts_with("collected 0 items");
    }

    /// Cargo prints `Running <target> (<path>)` (not with -q), then `running N tests`, then
    /// one `test result` line per test binary, doc tests included. Every count must be there:
    /// a line without one leaves the counts unknown.
    fn cargo(&mut self, trimmed: &str) {
        if cargo_label(trimmed) {
            // A binary that started but printed no result (it crashed) leaves the list unknown.
            self.binaries_counted &= self.running.is_none();
            self.label = Some(trimmed.to_owned());
            return;
        }
        if let Some(count) = running_count(trimmed) {
            self.binaries_counted &= self.running.is_none();
            self.running = Some(count);
            self.started = true;
            return;
        }
        let Some(rest) = trimmed.strip_prefix("test result:") else {
            return;
        };
        let words = split_words(rest);
        let state = words.first().map(String::as_str);
        let (Some(passed), Some(failed), Some(ignored), Some("ok" | "failed")) = (
            number_before(&words, "passed"),
            number_before(&words, "failed"),
            number_before(&words, "ignored"),
            state,
        ) else {
            self.broken = true;
            self.binaries_counted = false;
            self.label = None;
            self.running = None;
            return;
        };
        self.recognised = true;
        self.passed += passed;
        self.failed += failed;
        self.ignored += ignored;
        self.filtered |= number_before(&words, "filtered").is_some_and(|n| n > 0);
        let label = self.label.take();
        match self.running.take() {
            Some(total) => self.binaries.push(Binary {
                label,
                total,
                ignored,
                failed: state == Some("failed"),
            }),
            None => self.binaries_counted = false,
        }
    }

    /// node --test: "# pass 3" (TAP) or "ℹ pass 3" (spec), with fail, cancelled, skipped and
    /// todo counts. "tests" counts skipped ones too, so only "pass" counts as passing. True when
    /// the line was one of these.
    fn node(&mut self, trimmed: &str) -> bool {
        let Some(node) = trimmed
            .strip_prefix('#')
            .or_else(|| trimmed.strip_prefix('ℹ'))
        else {
            return false;
        };
        let mut words = node.split_whitespace();
        let (Some(key), Some(Ok(count)), None) = (
            words.next(),
            words.next().map(str::parse::<u64>),
            words.next(),
        ) else {
            return false;
        };
        match key {
            "pass" => *self.node_pass.get_or_insert(0) += count,
            "fail" => *self.node_fail.get_or_insert(0) += count,
            "cancelled" => self.failed += count,
            "skipped" | "todo" => self.ignored += count,
            _ => {}
        }
        true
    }

    /// unittest: "Ran 3 tests in 0.01s", then "OK", "OK (skipped=1, expected failures=1)" or
    /// "FAILED (failures=1, errors=1)". Skips, expected failures and unexpected successes are
    /// ignored by design; failures and errors failed; the rest passed.
    fn unittest(&mut self, trimmed: &str) {
        let words = split_words(trimmed);
        if words.first().is_some_and(|word| word == "ran")
            && let Some(count) = words.get(1).and_then(|word| word.parse::<u64>().ok())
            && words.get(2).is_some_and(|word| word.starts_with("test"))
        {
            *self.unittest_ran.get_or_insert(0) += count;
            self.unittest_closed = false;
            return;
        }
        if !(trimmed == "OK" || trimmed.starts_with("OK (") || trimmed.starts_with("FAILED ("))
            || self.unittest_ran.is_none()
        {
            return;
        }
        self.unittest_closed = true;
        let inside = trimmed
            .split_once('(')
            .and_then(|(_, rest)| rest.strip_suffix(')'))
            .unwrap_or_default();
        for pair in inside.split(',') {
            let Some((key, value)) = pair.split_once('=') else {
                continue;
            };
            let Ok(count) = value.trim().parse::<u64>() else {
                self.broken = true;
                continue;
            };
            match key.trim() {
                "failures" | "errors" => self.unittest_bad += count,
                "skipped" | "expected failures" | "unexpected successes" => {
                    self.unittest_ignored += count;
                }
                _ => {}
            }
        }
    }

    /// pytest, jest, vitest, mocha, bun, AVA and Jasmine count lines (`count_line`).
    fn counts(&mut self, trimmed: &str) {
        // jest `Test Suites: 1 failed, 1 passed, 2 total`, vitest `Test Files  1 failed | 1
        // passed (2)` and `Errors  1 error`: a test file that failed to run is a failure even
        // when every test that did run passed (and the script swallowed the exit code).
        for prefix in ["Test Suites:", "Test Files ", "Errors "] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                if let Some(counts) = count_line(rest.trim_start()) {
                    self.recognised = true;
                    for (count, kind) in counts {
                        if kind == Count::Failed {
                            self.failed += count;
                        }
                    }
                }
                return;
            }
        }
        if let Some(counts) = count_line(trimmed) {
            self.recognised = true;
            for (count, kind) in counts {
                match kind {
                    Count::Passed => self.passed += count,
                    Count::Failed => self.failed += count,
                    Count::Ignored => self.ignored += count,
                    Count::Filtered => self.filtered |= count > 0,
                    Count::Other => {}
                }
            }
        }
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
                match result {
                    GoResult::Passed => self.go_pass_lines += 1,
                    GoResult::Failed => self.go_tests_failed = true,
                    GoResult::Skipped => self.ignored += 1,
                }
                self.go_pending.push((result, name.to_owned()));
                return;
            }
        }
        let lower = line.to_ascii_lowercase();
        // "?   \texample.com/a\t[no test files]", "ok  \texample.com/a\t0.01s [no tests to run]".
        if lower.ends_with("[no test files]") || lower.ends_with("[no tests to run]") {
            self.go_packages = true;
            self.go_pending.clear();
            return;
        }
        let mut words = line.split_whitespace();
        let (Some(head), Some(package)) = (words.next(), words.next()) else {
            return;
        };
        if !(head == "ok" || head == "FAIL") || !line.contains('\t') {
            return;
        }
        self.go_packages = true;
        if head == "ok" {
            self.go_ok += 1;
        } else if line.ends_with("[build failed]") || line.ends_with("[setup failed]") {
            self.go_build_failed = true;
        } else {
            self.go_tests_failed = true;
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

/// Lowercase words of letters and digits.
fn split_words(line: &str) -> Vec<String> {
    line.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// The number right before `word`.
fn number_before(words: &[String], word: &str) -> Option<u64> {
    words
        .windows(2)
        .find(|pair| pair[1] == word)
        .and_then(|pair| pair[0].parse::<u64>().ok())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Count {
    Passed,
    Failed,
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
    let (mut specs, mut pending_specs, mut failed_specs) = (None, 0, 0);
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
            "passed" | "passing" | "pass" | "xpassed" => Count::Passed,
            "failed" | "failing" | "fail" | "errors" | "error" => Count::Failed,
            // Jasmine's failures are among its specs.
            "failures" | "failure" => {
                failed_specs += count;
                Count::Failed
            }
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
            "total" | "warnings" | "warning" | "rerun" | "known failures" | "known failure" => {
                Count::Other
            }
            _ => return None,
        };
        counts.push((count, kind));
    }
    // Jasmine's spec count includes pending and failed specs.
    if let Some(specs) = specs {
        counts.push((
            specs.saturating_sub(pending_specs + failed_specs),
            Count::Passed,
        ));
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
    let hooks = [format!("pre{script}"), format!("post{script}")];
    body_may_change(command, &scripts[script], depth)
        || hooks
            .iter()
            .filter_map(|hook| scripts.get(hook))
            .any(|body| body_may_change(command, body, depth))
}

/// A script body that is not one known read-only command.
fn body_may_change(command: &Value, body: &Value, depth: usize) -> bool {
    body.as_str().is_none_or(|body| {
        read_only_script(body, &command["cwd"]).is_none_or(|body| may_change(&body, depth + 1))
    })
}

/// Whether the `pre` and `post` hooks of a package test script (`npm test` runs `pretest`, the
/// tests, then `posttest`) may change files. The test script itself is judged as a test run.
/// Without a package.json there are no hooks; one that cannot be read leaves both unknown.
fn test_hooks_may_change(command: &Value) -> (bool, bool) {
    if command["launched"] != true
        || command_form(command).map(|(suite, _)| suite) != Some(Suite::Package)
    {
        return (false, false);
    }
    let args = words(command).unwrap_or_default();
    let script = match args.as_slice() {
        [run, script, ..] if run == "run" => script,
        [script, ..] => script,
        [] => return (false, false),
    };
    let Some(cwd) = command["cwd"].as_str() else {
        return (true, true);
    };
    if std::fs::metadata(Path::new(cwd).join("package.json"))
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
        return (false, false);
    }
    let Some(scripts) = package_scripts(command) else {
        return (true, true);
    };
    let hook = |name: String| {
        scripts
            .get(&name)
            .is_some_and(|body| body_may_change(command, body, 0))
    };
    (hook(format!("pre{script}")), hook(format!("post{script}")))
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
