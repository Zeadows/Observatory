// H3: test evidence by folder, runner, coverage and revision.

use super::*;
use crate::test_support::TempDir;

const CARGO_OK: &str = "test result: ok. 3 passed; 0 failed; 0 ignored; 0 filtered out";
const CARGO_FAIL: &str = "test result: FAILED. 2 passed; 1 failed; 0 ignored";

fn run(id: &str, program: &str, args: &[&str], exit: i32, cwd: &Path, stdout: &str) -> JsonValue {
    JsonValue::from(json!({
        "id": id,
        "command": {"program": program, "args": args, "cwd": cwd, "launched": true,
                    "status": "exited", "exitCode": exit, "stdout": stdout}
    }))
}

fn cargo(id: &str, args: &[&str], exit: i32, cwd: &Path, stdout: &str) -> JsonValue {
    let mut words = vec!["test"];
    words.extend_from_slice(args);
    run(id, "cargo", &words, exit, cwd, stdout)
}

fn command(program: &str, args: &[&str], cwd: &Path) -> JsonValue {
    run("cmd", program, args, 0, cwd, "")
}

fn edit() -> JsonValue {
    JsonValue::from(json!({"change": {"applied": true}}))
}

fn projects(root: &TempDir) -> BTreeSet<String> {
    [root.0.to_str().unwrap().to_owned()].into_iter().collect()
}

fn verdict(steps: &[JsonValue], root: &TempDir) -> Verdict {
    Evidence::new(steps).verdict(&projects(root), &[])
}

fn note(steps: &[JsonValue], root: &TempDir) -> Option<String> {
    verdict(steps, root).note(true, false)
}

#[test]
fn a_failure_of_one_runner_is_not_hidden_by_another_runner_passing() {
    let root = TempDir::in_workspace();
    let steps = [
        edit(),
        cargo("a", &["--offline"], 101, &root.0, CARGO_FAIL),
        run("b", "node", &["--test"], 0, &root.0, "# tests 4\n# pass 4"),
    ];
    let found = verdict(&steps, &root);
    assert_eq!(found.status, TestStatus::Failed);
    assert_eq!(
        found.note(true, false).as_deref(),
        Some("Not verified: cargo test failed.")
    );
    let evidence = Evidence::new(&steps);
    assert_eq!(
        evidence.json(&found),
        json!({"ids": ["a", "b"], "open": [{"check": "cargo test", "state": "failed"}],
               "allFolders": true})
    );
    // An edit in between does not clear the failure: only a passing rerun does.
    let steps = [
        cargo("a", &["--offline"], 101, &root.0, CARGO_FAIL),
        edit(),
        run("b", "node", &["--test"], 0, &root.0, "# tests 4"),
    ];
    assert_eq!(verdict(&steps, &root).status, TestStatus::Failed);
}

#[test]
fn a_later_passing_rerun_that_covers_as_much_clears_a_failure() {
    let root = TempDir::in_workspace();
    let fail = cargo("a", &["--offline"], 101, &root.0, CARGO_FAIL);
    let pass = cargo("b", &["--offline", "--quiet"], 0, &root.0, CARGO_OK);
    assert_eq!(
        verdict(&[fail.clone(), edit(), pass.clone()], &root).status,
        TestStatus::Verified
    );
    // A narrow failure is cleared by a full pass, but a narrow pass never clears a full failure.
    let narrow_fail = cargo("c", &["parser"], 101, &root.0, CARGO_FAIL);
    let narrow_pass = cargo("d", &["parser"], 0, &root.0, CARGO_OK);
    assert_eq!(
        verdict(&[narrow_fail.clone(), pass.clone()], &root).status,
        TestStatus::Verified
    );
    assert_eq!(
        verdict(&[fail.clone(), narrow_pass.clone()], &root).status,
        TestStatus::Failed
    );
    assert_eq!(
        verdict(&[narrow_fail, narrow_pass], &root).status,
        TestStatus::Partial
    );
    // A pass without the wider options leaves a failure with them open.
    let wide_fail = cargo("e", &["--", "--include-ignored"], 101, &root.0, CARGO_FAIL);
    assert_eq!(
        verdict(&[wide_fail.clone(), pass.clone()], &root).status,
        TestStatus::Failed
    );
    let release = cargo("f", &["--release"], 0, &root.0, CARGO_OK);
    assert_eq!(
        verdict(&[fail.clone(), release], &root).status,
        TestStatus::Failed
    );
    // A run that never finished stays open too, and says so.
    let stopped = JsonValue::from(json!({"id": "g", "command": {
        "program": "cargo", "args": ["test"], "cwd": root.0, "launched": true,
        "status": "timedOut", "exitCode": null}}));
    assert_eq!(
        note(std::slice::from_ref(&stopped), &root).as_deref(),
        Some("Not verified: cargo test did not finish.")
    );
    assert_eq!(
        verdict(&[stopped, pass], &root).status,
        TestStatus::Verified
    );
}

#[test]
fn a_run_that_found_no_tests_is_not_verification() {
    let root = TempDir::in_workspace();
    for (program, args, output) in [
        (
            "cargo",
            &["test"][..],
            "running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored",
        ),
        ("node", &["--test"], "ℹ tests 0\nℹ pass 0"),
        ("node", &["--test"], "# tests 0"),
        (
            "pytest",
            &[],
            "collected 0 items\n\n=== no tests ran in 0.01s ===",
        ),
        ("python", &["-m", "unittest"], "Ran 0 tests in 0.000s\n\nOK"),
        (
            "go",
            &["test", "./..."],
            "?   \texample.com/a\t[no test files]",
        ),
    ] {
        let steps = [edit(), run("a", program, args, 0, &root.0, output)];
        let found = verdict(&steps, &root);
        assert_eq!(found.status, TestStatus::NotVerified, "{program} {args:?}");
        assert!(
            found
                .note(true, false)
                .unwrap()
                .ends_with(" found no tests."),
            "{program} {args:?}"
        );
    }
    // Doc tests with zero tests next to unit tests that ran still count as a pass.
    let mixed =
        "test result: ok. 3 passed; 0 failed\n   Doc-tests x\ntest result: ok. 0 passed; 0 failed";
    assert_eq!(
        verdict(&[cargo("a", &[], 0, &root.0, mixed)], &root).status,
        TestStatus::Verified
    );
    // Output that shows no counts is not empty, but it is not evidence of a pass either.
    let found = verdict(
        &[edit(), run("a", "npm", &["test"], 0, &root.0, "done")],
        &root,
    );
    assert_eq!(found.status, TestStatus::NotVerified);
    assert!(found.empty.is_empty());
    assert_eq!(
        found.note(true, false).as_deref(),
        Some("Not verified: npm test succeeded, but its output did not show any test results.")
    );
}

#[test]
fn narrower_flags_than_the_requested_check_do_not_count_as_the_check() {
    let root = TempDir::in_workspace();
    let cwd = root.0.to_str().unwrap();
    let requested =
        json!({"program": "cargo", "args": ["test", "--workspace", "--", "--include-ignored"]});
    let plain = cargo("a", &[], 0, &root.0, CARGO_OK);
    let wide = cargo(
        "b",
        &["--all", "--", "--include-ignored"],
        0,
        &root.0,
        CARGO_OK,
    );
    let evidence = Evidence::new(std::slice::from_ref(&plain));
    assert_eq!(
        evidence
            .verdict(&projects(&root), std::slice::from_ref(&requested))
            .status,
        TestStatus::Partial
    );
    let mut at_root = requested.clone();
    at_root["cwd"] = json!(cwd);
    assert!(!evidence.ran(&at_root));
    assert_eq!(evidence.passes(&at_root), 0);
    let evidence = Evidence::new(&[plain, wide]);
    assert_eq!(
        evidence
            .verdict(&projects(&root), std::slice::from_ref(&requested))
            .status,
        TestStatus::Verified
    );
    assert!(evidence.ran(&at_root));
    assert_eq!(evidence.passes(&at_root), 1);
    // A different runner than the one asked for is not the check either.
    let node = Evidence::new(&[run("c", "node", &["--test"], 0, &root.0, "# tests 2")]);
    assert_eq!(
        node.verdict(&projects(&root), std::slice::from_ref(&requested))
            .status,
        TestStatus::Partial
    );
}

#[test]
fn a_command_that_may_change_files_after_a_pass_makes_it_stale() {
    let root = TempDir::in_workspace();
    let pass = cargo("a", &[], 0, &root.0, CARGO_OK);
    let writer = command("node", &["fix.mjs"], &root.0);
    let found = verdict(&[edit(), pass.clone(), writer.clone()], &root);
    assert_eq!(found.status, TestStatus::NotVerified);
    assert_eq!(
        found.note(true, false).as_deref(),
        Some("Not verified: a command that may have changed files ran after the tests.")
    );
    assert_eq!(
        found.note(false, false).as_deref(),
        Some("Not verified: a command that may have changed files ran after the tests.")
    );
    let requested = json!({"program": "cargo", "args": ["test"], "cwd": root.0});
    let evidence = Evidence::new(&[pass.clone(), writer.clone()]);
    assert_eq!(evidence.passes(&requested), 0);
    assert!(!evidence.ran(&requested));
    // Rerunning after the command verifies again.
    let rerun = cargo("b", &[], 0, &root.0, CARGO_OK);
    assert_eq!(
        verdict(&[pass.clone(), writer, rerun], &root).status,
        TestStatus::Verified
    );
    // Reading, checking and fixing commands.
    for (program, args, changes) in [
        ("git", &["status"][..], false),
        ("git", &["diff", "--stat"], false),
        ("git", &["diff", "--output=x.patch"], true),
        ("git", &["checkout", "."], true),
        ("cargo", &["check"], false),
        ("cargo", &["clippy", "--fix"], true),
        ("rg", &["fn main"], false),
        ("python", &["--version"], false),
        ("python", &["make.py"], true),
    ] {
        let steps = [pass.clone(), command(program, args, &root.0)];
        let status = verdict(&steps, &root).status;
        assert_eq!(
            status != TestStatus::Verified,
            changes,
            "{program} {args:?}"
        );
    }
    // A command that was refused did not run, so it changed nothing.
    let refused = JsonValue::from(json!({"command": {"program": "node", "args": ["fix.mjs"],
        "cwd": root.0, "launched": false}}));
    assert_eq!(
        verdict(&[pass, refused], &root).status,
        TestStatus::Verified
    );
}

#[test]
fn the_latest_run_of_the_same_check_wins_and_many_failures_are_listed_briefly() {
    let root = TempDir::in_workspace();
    let pass = cargo("a", &[], 0, &root.0, CARGO_OK);
    let ignored = cargo(
        "b",
        &[],
        0,
        &root.0,
        "test result: ok. 1 passed; 0 failed; 2 ignored",
    );
    assert_eq!(
        verdict(&[pass.clone(), ignored], &root).status,
        TestStatus::Partial
    );
    let steps = [
        cargo("a", &[], 101, &root.0, CARGO_FAIL),
        run("b", "node", &["--test"], 1, &root.0, ""),
        run("c", "pytest", &[], 1, &root.0, ""),
        run("d", "npm", &["test"], 1, &root.0, ""),
    ];
    assert_eq!(
        note(&steps, &root).as_deref(),
        Some("Not verified: cargo test failed, node --test failed and 2 more.")
    );
}

#[test]
fn a_pass_in_a_parent_folder_clears_a_failure_only_when_it_tested_that_folder() {
    let root = TempDir::in_workspace();
    let member = root.0.join("packages").join("api");
    std::fs::create_dir_all(&member).unwrap();
    // Monorepo: the package's tests fail, the root's own tests pass.
    let steps = [
        run("a", "npm", &["test"], 1, &member, ""),
        run("b", "npm", &["test"], 0, &root.0, "done"),
    ];
    assert_eq!(verdict(&steps, &root).status, TestStatus::Failed);
    let steps = [
        run("a", "pytest", &[], 1, &member, ""),
        run("b", "pytest", &[], 0, &root.0, "3 passed"),
    ];
    assert_eq!(verdict(&steps, &root).status, TestStatus::Failed);
    // `cargo test` at a root package tests only that package.
    std::fs::write(
        root.0.join("Cargo.toml"),
        "[package]\nname = \"root\"\n\n[workspace]\nmembers = [\"packages/api\"]\n",
    )
    .unwrap();
    let fail = cargo("a", &[], 101, &member, CARGO_FAIL);
    let plain = cargo("b", &[], 0, &root.0, CARGO_OK);
    assert_eq!(
        verdict(&[fail.clone(), plain], &root).status,
        TestStatus::Failed
    );
    // `cargo test --workspace` at the workspace root tests every member.
    let whole = cargo("c", &["--workspace"], 0, &root.0, CARGO_OK);
    assert_eq!(
        verdict(&[fail.clone(), whole.clone()], &root).status,
        TestStatus::Verified
    );
    // Not when the member starts a workspace of its own, or the root excludes folders.
    std::fs::write(
        member.join("Cargo.toml"),
        "[package]\nname = \"api\"\n\n[workspace]\n",
    )
    .unwrap();
    assert_eq!(
        verdict(&[fail.clone(), whole.clone()], &root).status,
        TestStatus::Failed
    );
    std::fs::remove_file(member.join("Cargo.toml")).unwrap();
    std::fs::write(
        root.0.join("Cargo.toml"),
        "[workspace]\nmembers = [\"packages/*\"]\nexclude = [\"packages/api\"]\n",
    )
    .unwrap();
    assert_eq!(verdict(&[fail, whole], &root).status, TestStatus::Failed);
}

#[test]
fn cut_output_is_judged_by_exit_code_never_as_no_tests() {
    let root = TempDir::in_workspace();
    // The newest part of a large workspace run: only empty doc-test summaries are left.
    let tail = "   Doc-tests b\n\nrunning 0 tests\ntest result: ok. 0 passed; 0 failed";
    let cut = JsonValue::from(json!({"id": "a", "command": {
        "program": "cargo", "args": ["test", "--workspace"], "cwd": root.0, "launched": true,
        "status": "exited", "exitCode": 0, "stdout": tail, "truncated": true}}));
    let found = verdict(&[edit(), cut], &root);
    assert_eq!(found.status, TestStatus::Partial);
    assert!(found.empty.is_empty());
    // The same output, not cut, does show that no tests ran.
    let whole = cargo("a", &["--workspace"], 0, &root.0, tail);
    assert_eq!(
        verdict(&[edit(), whole], &root).status,
        TestStatus::NotVerified
    );
}

#[test]
fn repeated_identical_passes_each_count() {
    let root = TempDir::in_workspace();
    let requested = json!({"program": "cargo", "args": ["test"], "cwd": root.0});
    let pass = cargo("a", &[], 0, &root.0, CARGO_OK);
    let narrow = cargo("n", &["parser"], 0, &root.0, CARGO_OK);
    let fail = cargo("f", &[], 101, &root.0, CARGO_FAIL);
    for (steps, count) in [
        (vec![pass.clone()], 1),
        (vec![pass.clone(), pass.clone()], 2),
        // A narrower pass in between neither counts nor stops the count.
        (vec![pass.clone(), narrow, pass.clone()], 2),
        // A failure stops it: only the passes after it count.
        (vec![pass.clone(), fail, pass.clone()], 1),
        // Passes before an edit are of an older revision.
        (vec![pass.clone(), edit(), pass.clone()], 1),
    ] {
        assert_eq!(Evidence::new(&steps).passes(&requested), count, "{steps:?}");
    }
}

#[test]
fn read_only_checks_keep_a_pass_current() {
    let root = TempDir::in_workspace();
    let pass = cargo("a", &[], 0, &root.0, CARGO_OK);
    for (program, args, changes) in [
        ("cargo", &["fmt", "--check"][..], false),
        ("cargo", &["fmt", "--", "--check"], false),
        ("cargo", &["fmt"], true),
        ("cargo", &["clippy", "--all-targets"], false),
        ("cargo", &["clippy", "--fix", "--allow-dirty"], true),
        ("npx", &["tsc", "--noEmit"], false),
        ("npx", &["tsc"], true),
        ("tsc", &["--noEmit"], false),
        ("tsc", &["--build", "--noEmit"], true),
        ("npm", &["run", "lint", "--", "--fix"], true),
        ("npx", &["prettier", "--write", "."], true),
        ("git", &["-C", "app", "status"], false),
        ("git", &["-C", "app", "diff"], false),
        ("git", &["-C", "a", "-C", "b", "log", "-1"], false),
        ("git", &["-C", "app", "checkout", "."], true),
        ("git", &["branch"], false),
        ("git", &["branch", "-a", "-vv"], false),
        ("git", &["branch", "--show-current"], false),
        ("git", &["branch", "feature"], true),
        ("git", &["branch", "-D", "feature"], true),
        ("git", &["branch", "-m", "new"], true),
    ] {
        let steps = [pass.clone(), command(program, args, &root.0)];
        let status = verdict(&steps, &root).status;
        assert_eq!(
            status != TestStatus::Verified,
            changes,
            "{program} {args:?}"
        );
    }
}

#[test]
fn bun_test_is_its_own_runner() {
    let root = TempDir::in_workspace();
    let steps = [
        run("a", "npm", &["test"], 1, &root.0, ""),
        run("b", "bun", &["test"], 0, &root.0, "4 pass"),
    ];
    assert_eq!(
        note(&steps, &root).as_deref(),
        Some("Not verified: npm test failed.")
    );
    let steps = [
        run("a", "bun", &["test"], 1, &root.0, ""),
        run("b", "npm", &["test"], 0, &root.0, "done"),
    ];
    assert_eq!(verdict(&steps, &root).status, TestStatus::Failed);
    let steps = [
        run("a", "bun", &["test"], 1, &root.0, ""),
        run("b", "bun", &["test"], 0, &root.0, "4 pass"),
    ];
    assert_eq!(verdict(&steps, &root).status, TestStatus::Verified);
}

// H3 re-review (2026-12-17): evidence must be affirmative, failures global, clearance demonstrated
// and every requested suite kept.

#[test]
fn exit_zero_without_test_counts_is_not_verified() {
    let root = TempDir::in_workspace();
    for (program, args, output) in [
        ("cargo", &["test"][..], CARGO_OK),
        ("node", &["--test"], "# tests 4\n# pass 4"),
        ("node", &["--test"], "ℹ tests 4\nℹ pass 4"),
        ("pytest", &[], "==== 3 passed in 0.12s ===="),
        (
            "python",
            &["-m", "unittest"],
            "...\nRan 3 tests in 0.001s\n\nOK",
        ),
        ("go", &["test", "./..."], "ok  \texample.com/a\t0.01s"),
        ("npm", &["test"], "Tests:       3 passed, 3 total"),
        ("npm", &["test"], "  3 passing (12ms)"),
        ("bun", &["test"], " 4 pass\n 0 fail"),
    ] {
        let steps = [edit(), run("a", program, args, 0, &root.0, output)];
        assert_eq!(
            verdict(&steps, &root).status,
            TestStatus::Verified,
            "{program} {args:?}"
        );
    }
    for output in ["", "done", "Build finished", "All good!"] {
        let steps = [edit(), run("a", "npm", &["test"], 0, &root.0, output)];
        let found = verdict(&steps, &root);
        assert_eq!(found.status, TestStatus::NotVerified, "{output:?}");
        assert_eq!(found.unconfirmed, ["npm test"], "{output:?}");
    }
    // It neither clears an earlier failure nor counts as a scheduled pass, but it did run.
    let fail = run("a", "npm", &["test"], 1, &root.0, "");
    let quiet = run("b", "npm", &["test"], 0, &root.0, "done");
    assert_eq!(
        verdict(&[fail, quiet.clone()], &root).status,
        TestStatus::Failed
    );
    let requested = json!({"program": "npm", "args": ["test"], "cwd": root.0});
    let evidence = Evidence::new(std::slice::from_ref(&quiet));
    assert_eq!(evidence.passes(&requested), 0);
    assert!(evidence.ran(&requested));
    // Two such checks are named together.
    let script = run("c", "node", &["run-tests.mjs"], 0, &root.0, "ok");
    assert_eq!(
        verdict(&[edit(), quiet, script], &root)
            .note(true, false)
            .as_deref(),
        Some(
            "Not verified: node run-tests.mjs, npm test succeeded, but their output did not show any test results."
        )
    );
}

#[test]
fn a_failure_outside_the_changed_projects_stays_open_and_is_named() {
    let root = TempDir::in_workspace();
    let a = root.0.join("a");
    let b = root.0.join("b");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let changed: BTreeSet<String> = [a.to_str().unwrap().to_owned()].into_iter().collect();
    let steps = [
        edit(),
        cargo("x", &[], 101, &b, CARGO_FAIL),
        cargo("y", &[], 0, &a, CARGO_OK),
    ];
    let evidence = Evidence::new(&steps);
    let found = evidence.verdict(&changed, &[]);
    assert_eq!(found.status, TestStatus::Failed);
    assert_eq!(
        found.note(true, false).as_deref(),
        Some("Not verified: cargo test in b failed.")
    );
    assert_eq!(
        evidence.json(&found),
        json!({"ids": ["x", "y"], "open": [{"check": "cargo test in b", "state": "failed"}],
               "allFolders": true})
    );
    // A pass in B itself clears it.
    let mut fixed = steps.to_vec();
    fixed.push(cargo("z", &[], 0, &b, CARGO_OK));
    assert_eq!(
        Evidence::new(&fixed).verdict(&changed, &[]).status,
        TestStatus::Verified
    );
}

#[test]
fn a_skipped_cut_or_narrower_rerun_does_not_clear_a_failure() {
    let root = TempDir::in_workspace();
    let fail = cargo("a", &[], 101, &root.0, CARGO_FAIL);
    let skipped = cargo(
        "b",
        &[],
        0,
        &root.0,
        "test result: ok. 1 passed; 0 failed; 2 ignored",
    );
    let cut = JsonValue::from(json!({"id": "c", "command": {
        "program": "cargo", "args": ["test"], "cwd": root.0, "launched": true,
        "status": "exited", "exitCode": 0, "stdout": CARGO_OK, "truncated": true}}));
    let node = run("d", "node", &["--test"], 0, &root.0, "# tests 4");
    for rerun in [skipped, cut] {
        // Not even when another complete runner passes afterwards.
        let steps = [fail.clone(), rerun, node.clone()];
        assert_eq!(verdict(&steps, &root).status, TestStatus::Failed);
    }
    // A named pytest file may lie outside default discovery: a default run does not clear it.
    let file_fail = run("e", "pytest", &["tests/test_x.py"], 1, &root.0, "1 failed");
    let default = run("f", "pytest", &[], 0, &root.0, "3 passed");
    assert_eq!(
        verdict(&[file_fail.clone(), default.clone()], &root).status,
        TestStatus::Failed
    );
    // Rerunning that file, alone or with more files, does; extra options that narrow do not.
    let again = run(
        "g",
        "python",
        &["-m", "pytest", "tests/test_x.py"],
        0,
        &root.0,
        "1 passed",
    );
    let more = run(
        "h",
        "pytest",
        &["tests/test_x.py", "tests/test_y.py"],
        0,
        &root.0,
        "2 passed",
    );
    let narrowed = run(
        "i",
        "pytest",
        &["tests/test_x.py", "-k", "one"],
        0,
        &root.0,
        "1 passed",
    );
    for (rerun, cleared) in [(again, true), (more, true), (narrowed, false)] {
        let steps = [file_fail.clone(), rerun, default.clone()];
        let status = verdict(&steps, &root).status;
        assert_eq!(status == TestStatus::Verified, cleared, "{steps:?}");
    }
    // A `-k` filter only picks from what the default run finds.
    let filtered = run("j", "pytest", &["-k", "one"], 1, &root.0, "1 failed");
    assert_eq!(
        verdict(&[filtered, default], &root).status,
        TestStatus::Verified
    );
}

#[test]
fn a_projects_own_test_script_and_node_discovery_are_separate_checks() {
    let root = TempDir::in_workspace();
    let script_fail = run(
        "a",
        "node",
        &["run-tests.mjs"],
        1,
        &root.0,
        "# tests 3\n# fail 1",
    );
    let script_pass = run("b", "node", &["run-tests.mjs"], 0, &root.0, "# tests 3");
    let discovery_fail = run("c", "node", &["--test"], 1, &root.0, "# tests 3\n# fail 1");
    let discovery_pass = run("d", "node", &["--test"], 0, &root.0, "# tests 3");
    for (steps, status) in [
        (
            [script_fail.clone(), discovery_pass.clone()],
            TestStatus::Failed,
        ),
        (
            [discovery_fail.clone(), script_pass.clone()],
            TestStatus::Failed,
        ),
        ([script_fail, script_pass], TestStatus::Verified),
        ([discovery_fail, discovery_pass], TestStatus::Verified),
    ] {
        assert_eq!(verdict(&steps, &root).status, status, "{steps:?}");
    }
}

#[test]
fn every_requested_test_command_needs_its_own_pass() {
    let root = TempDir::in_workspace();
    let a = root.0.join("a");
    let b = root.0.join("b");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let asked = super::super::agent::requested_tests(
        "Run `cargo test` and then `npm test`, and `cargo test` again.",
    );
    assert_eq!(
        asked,
        [
            json!({"program": "cargo", "args": ["test"]}),
            json!({"program": "npm", "args": ["test"]})
        ]
    );
    let cargo_pass = cargo("x", &[], 0, &root.0, CARGO_OK);
    let npm_pass = run("y", "npm", &["test"], 0, &root.0, "3 passing");
    let one = projects(&root);
    let found = Evidence::new(std::slice::from_ref(&cargo_pass)).verdict(&one, &asked);
    assert_eq!(found.status, TestStatus::Partial);
    assert_eq!(
        found.note(true, false).as_deref(),
        Some(
            "Partially verified: npm test, which you asked for, did not pass after the last change."
        )
    );
    assert_eq!(
        Evidence::new(&[cargo_pass, npm_pass])
            .verdict(&one, &asked)
            .status,
        TestStatus::Verified
    );
    // A request for cargo is not met by node alone, with no changed project or with several.
    let cargo_only = [json!({"program": "cargo", "args": ["test"]})];
    let node_at = |cwd: &Path| run("n", "node", &["--test"], 0, cwd, "# tests 2");
    let none = BTreeSet::new();
    assert_eq!(
        Evidence::new(&[node_at(&root.0)])
            .verdict(&none, &cargo_only)
            .status,
        TestStatus::Partial
    );
    let both: BTreeSet<String> = [&a, &b]
        .iter()
        .map(|dir| dir.to_str().unwrap().to_owned())
        .collect();
    let nodes = [node_at(&a), node_at(&b)];
    assert_eq!(
        Evidence::new(&nodes).verdict(&both, &cargo_only).status,
        TestStatus::Partial
    );
    let mixed = [cargo("c", &[], 0, &a, CARGO_OK), node_at(&b)];
    assert_eq!(
        Evidence::new(&mixed).verdict(&both, &cargo_only).status,
        TestStatus::Verified
    );
    // A narrower pass than the request is not the request.
    let filtered = [
        cargo("f", &["parser"], 0, &a, CARGO_OK),
        node_at(&b),
        node_at(&a),
    ];
    assert_eq!(
        Evidence::new(&filtered).verdict(&both, &cargo_only).status,
        TestStatus::Partial
    );
}

#[test]
fn package_scripts_count_as_read_only_only_when_their_body_is() {
    let root = TempDir::in_workspace();
    let pass = cargo("a", &[], 0, &root.0, CARGO_OK);
    let changes = |program: &str, args: &[&str]| {
        let steps = [pass.clone(), command(program, args, &root.0)];
        verdict(&steps, &root).status != TestStatus::Verified
    };
    // No package.json: the script's effect is unknown, whatever its name.
    for (program, args) in [
        ("npm", &["run", "lint"][..]),
        ("npm", &["run", "typecheck"]),
        ("pnpm", &["lint"]),
        ("npm", &["run", "build"]),
        ("npm", &["run"]),
    ] {
        assert!(changes(program, args), "{program} {args:?}");
    }
    std::fs::write(
        root.0.join("package.json"),
        r#"{"scripts": {
            "lint": "eslint .", "typecheck": "tsc --noEmit", "check": "prettier --check src",
            "nested": "npm run lint", "fixlint": "eslint . --fix", "format": "prettier --write .",
            "chain": "eslint . && prettier --write .", "build": "vite build",
            "loop": "npm run loop"
        }}"#,
    )
    .unwrap();
    for (program, args, changed) in [
        ("npm", &["run", "lint"][..], false),
        ("pnpm", &["lint"], false),
        ("yarn", &["typecheck"], false),
        ("npm", &["run", "check"], false),
        ("npm", &["run", "nested"], false),
        ("npm", &["run", "lint", "--", "--quiet"], true),
        ("npm", &["run", "fixlint"], true),
        ("npm", &["run", "format"], true),
        ("npm", &["run", "chain"], true),
        ("npm", &["run", "build"], true),
        ("npm", &["run", "loop"], true),
        ("npm", &["run", "missing"], true),
        ("npm", &["install"], true),
        // The same grammar as direct tools.
        ("eslint", &["."], false),
        ("eslint", &[".", "-o", "report.txt"], true),
        ("npx", &["prettier", "--check", "."], false),
        ("prettier", &["."], true),
    ] {
        assert_eq!(changes(program, args), changed, "{program} {args:?}");
    }
}
