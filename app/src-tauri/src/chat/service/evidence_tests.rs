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
        run(
            "b",
            "node",
            &["--test"],
            0,
            &root.0,
            "# tests 4\n# pass 4\n# fail 0",
        ),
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
        run(
            "b",
            "node",
            &["--test"],
            0,
            &root.0,
            "# tests 4\n# pass 4\n# fail 0",
        ),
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
        ("node", &["--test"], "ℹ tests 0\nℹ pass 0\nℹ fail 0"),
        ("node", &["--test"], "# tests 0\n# pass 0\n# fail 0"),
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
    let mixed = "test result: ok. 3 passed; 0 failed; 0 ignored\n   Doc-tests x\n\
         test result: ok. 0 passed; 0 failed; 0 ignored";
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
    let node = Evidence::new(&[run(
        "c",
        "node",
        &["--test"],
        0,
        &root.0,
        "# tests 2\n# pass 2\n# fail 0",
    )]);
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
    assert_eq!(found.status, TestStatus::NotVerified);
    assert!(found.empty.is_empty());
    assert_eq!(
        found.note(true, false).as_deref(),
        Some(
            "Not verified: cargo test succeeded, but its output was cut short before the test counts."
        )
    );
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
        ("node", &["--test"], "# tests 4\n# pass 4\n# fail 0"),
        ("node", &["--test"], "ℹ tests 4\nℹ pass 4\nℹ fail 0"),
        ("pytest", &[], "==== 3 passed in 0.12s ===="),
        (
            "python",
            &["-m", "unittest"],
            "...\nRan 3 tests in 0.001s\n\nOK",
        ),
        (
            "go",
            &["test", "-v", "./..."],
            "=== RUN   TestA\n--- PASS: TestA (0.00s)\nPASS\nok  \texample.com/a\t0.01s",
        ),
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
        assert_eq!(
            found.unconfirmed,
            [("npm test".to_owned(), false)],
            "{output:?}"
        );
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
    let node = run(
        "d",
        "node",
        &["--test"],
        0,
        &root.0,
        "# tests 4\n# pass 4\n# fail 0",
    );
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
        "# tests 3\n# pass 2\n# fail 1",
    );
    let script_pass = run(
        "b",
        "node",
        &["run-tests.mjs"],
        0,
        &root.0,
        "# tests 3\n# pass 3\n# fail 0",
    );
    let discovery_fail = run(
        "c",
        "node",
        &["--test"],
        1,
        &root.0,
        "# tests 3\n# pass 2\n# fail 1",
    );
    let discovery_pass = run(
        "d",
        "node",
        &["--test"],
        0,
        &root.0,
        "# tests 3\n# pass 3\n# fail 0",
    );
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
    let node_at = |cwd: &Path| {
        run(
            "n",
            "node",
            &["--test"],
            0,
            cwd,
            "# tests 2\n# pass 2\n# fail 0",
        )
    };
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

// H3 follow-up review (2026-12-17): narrower reruns, filtered and ignored tests, requested checks,
// npm hooks and summary lines.

#[test]
fn a_narrower_rerun_never_clears_a_wider_failure() {
    let root = TempDir::in_workspace();
    let status = |steps: &[JsonValue]| verdict(steps, &root).status;
    for (failed, narrower, output) in [
        (
            &["pytest"][..],
            &["pytest", "tests/test_a.py"][..],
            "1 passed in 0.01s",
        ),
        (
            &["node", "--test"],
            &["node", "--test", "a.test.js"],
            "# tests 1\n# pass 1\n# fail 0",
        ),
        (
            &["python", "-m", "unittest"],
            &["python", "-m", "unittest", "tests.test_a"],
            "Ran 1 test in 0.001s\n\nOK",
        ),
        (
            &["pytest", "-k", "one"],
            &["pytest", "-k", "one", "x.py"],
            "1 passed in 0.01s",
        ),
    ] {
        let fail = run(
            "a",
            failed[0],
            &failed[1..],
            1,
            &root.0,
            "1 failed in 0.01s",
        );
        let pass = run("b", narrower[0], &narrower[1..], 0, &root.0, output);
        assert_eq!(
            status(&[fail.clone(), pass]),
            TestStatus::Failed,
            "{narrower:?}"
        );
        // The same check again, or a wider one, does clear it.
        let again = run("c", failed[0], &failed[1..], 0, &root.0, output);
        assert_ne!(status(&[fail, again]), TestStatus::Failed, "{failed:?}");
    }
    // More files than the failing run named is wider.
    let fail = run(
        "a",
        "node",
        &["--test", "a.test.js"],
        1,
        &root.0,
        "# tests 1\n# pass 0\n# fail 1",
    );
    let more = run(
        "b",
        "node",
        &["--test", "a.test.js", "b.test.js"],
        0,
        &root.0,
        "# tests 2\n# pass 2\n# fail 0",
    );
    assert_eq!(status(&[fail, more]), TestStatus::Partial);
}

const CARGO_PARSER_FAIL: &str = "running 1 test\ntest parser::reads ... FAILED\n\nfailures:\n\n\
---- parser::reads stdout ----\nassertion failed\n\nfailures:\n    parser::reads\n\n\
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 40 filtered out; finished in 0.01s";
const CARGO_PARSER_OK: &str = "running 1 test\ntest parser::reads ... ok\n\n\
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 40 filtered out; finished in 0.01s";

#[test]
fn a_narrowed_rerun_of_the_same_check_clears_its_own_failure() {
    let root = TempDir::in_workspace();
    let fail = cargo("a", &["parser"], 101, &root.0, CARGO_PARSER_FAIL);
    let pass = cargo("b", &["parser"], 0, &root.0, CARGO_PARSER_OK);
    let found = verdict(&[edit(), fail.clone(), pass], &root);
    assert_eq!(found.status, TestStatus::Partial);
    assert_eq!(
        found.note(true, false).as_deref(),
        Some("Partially verified: the tests that ran passed, but the full suite did not run.")
    );
    let fail = run(
        "c",
        "pytest",
        &["-k", "one"],
        1,
        &root.0,
        "=== 1 failed, 5 deselected in 0.10s ===",
    );
    let pass = run(
        "d",
        "pytest",
        &["-k", "one"],
        0,
        &root.0,
        "=== 1 passed, 5 deselected in 0.05s ===",
    );
    assert_eq!(verdict(&[fail, pass], &root).status, TestStatus::Partial);
    // A full run with tests filtered out is not the full suite.
    let filtered = run(
        "e",
        "pytest",
        &[],
        0,
        &root.0,
        "3 passed, 2 deselected in 0.1s",
    );
    assert_eq!(verdict(&[filtered], &root).status, TestStatus::Partial);
}

#[test]
fn ignored_tests_clear_a_failure_only_when_the_failing_tests_cannot_be_among_them() {
    let root = TempDir::in_workspace();
    let status = |steps: &[JsonValue]| verdict(steps, &root).status;
    // This repository's own suite ignores one test.
    let ignored_one = "test store::slow ... ignored\n\
                       test result: ok. 41 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out";
    let pass = cargo("p", &[], 0, &root.0, ignored_one);
    let fail = cargo(
        "f",
        &[],
        101,
        &root.0,
        "test store::slow ... ignored\n\
         test result: FAILED. 40 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out",
    );
    // The same check with the same ignored count clears it, and a test ignored by design does
    // not stop the full suite from verifying.
    let found = verdict(&[fail.clone(), edit(), pass.clone()], &root);
    assert_eq!((found.status, found.ignored), (TestStatus::Verified, 1));
    // The same counts without names (`cargo test -q`) cannot show which test is ignored now.
    let quiet_fail = cargo("qf", &["-q"], 101, &root.0, &quiet(&[(40, 1, 1)]));
    let quiet_pass = cargo("qp", &["-q"], 0, &root.0, &quiet(&[(41, 0, 1)]));
    assert_eq!(
        verdict(&[quiet_fail, edit(), quiet_pass], &root).status,
        TestStatus::Partial
    );
    // More ignored than the failure showed, with nothing to tell which: still open.
    let none_ignored = cargo("g", &[], 101, &root.0, CARGO_FAIL);
    assert_eq!(
        status(&[none_ignored.clone(), pass.clone()]),
        TestStatus::Failed
    );
    // Unless an earlier run of the same check showed that many ignored (cargo stops at the
    // first failing test binary, so a failure can show fewer).
    assert_eq!(
        status(&[pass.clone(), none_ignored.clone(), edit(), pass.clone()]),
        TestStatus::Verified
    );
    // The output names the failing test as passed, or lists the ignored ones and it is not one.
    let named_fail = "test a::fails ... FAILED\ntest result: FAILED. 1 passed; 1 failed; 0 ignored";
    let named_fail = cargo("h", &[], 101, &root.0, named_fail);
    let listed = "test a::fails ... ok\ntest b::slow ... ignored\n\
                  test result: ok. 2 passed; 0 failed; 1 ignored";
    assert_eq!(
        status(&[named_fail.clone(), cargo("i", &[], 0, &root.0, listed)]),
        TestStatus::Verified
    );
    let hidden = "test a::fails ... ignored\ntest result: ok. 1 passed; 0 failed; 1 ignored";
    assert_eq!(
        status(&[named_fail, cargo("j", &[], 0, &root.0, hidden)]),
        TestStatus::Failed
    );
    // A build error ran no tests, so no test can have been hidden.
    let build = cargo(
        "k",
        &[],
        101,
        &root.0,
        "error[E0308]: mismatched types\nerror: could not compile `app`",
    );
    assert_eq!(status(&[build, pass.clone()]), TestStatus::Verified);
    // Pytest's verbose and short summaries name tests too.
    let fail = run(
        "l",
        "pytest",
        &[],
        1,
        &root.0,
        "FAILED tests/test_a.py::test_x - assert 1 == 2\n=== 1 failed, 2 passed in 0.1s ===",
    );
    let skipped_other = "tests/test_a.py::test_x PASSED [ 33%]\n\
                         tests/test_a.py::test_y SKIPPED (slow) [ 66%]\n\
                         tests/test_a.py::test_z PASSED [100%]\n=== 2 passed, 1 skipped in 0.1s ===";
    let skipped_failing = "tests/test_a.py::test_x SKIPPED (slow) [ 50%]\n\
                           tests/test_a.py::test_z PASSED [100%]\n=== 1 passed, 1 skipped in 0.1s ===";
    assert_eq!(
        status(&[
            fail.clone(),
            run("m", "pytest", &["-v"], 0, &root.0, skipped_other)
        ]),
        TestStatus::Verified
    );
    assert_eq!(
        status(&[
            fail,
            run("n", "pytest", &["-v"], 0, &root.0, skipped_failing)
        ]),
        TestStatus::Failed
    );
    // Cut output never clears, even with matching counts.
    let cut = JsonValue::from(json!({"id": "o", "command": {
        "program": "cargo", "args": ["test"], "cwd": root.0, "launched": true,
        "status": "exited", "exitCode": 0, "stdout": ignored_one, "truncated": true}}));
    assert_eq!(status(&[fail_with(&root), cut]), TestStatus::Failed);
}

fn fail_with(root: &TempDir) -> JsonValue {
    cargo(
        "f",
        &[],
        101,
        &root.0,
        "test result: FAILED. 40 passed; 1 failed; 1 ignored",
    )
}

#[test]
fn a_requested_check_is_met_by_a_pass_of_it_or_a_wider_one_in_a_changed_project() {
    let root = TempDir::in_workspace();
    let a = root.0.join("a");
    let b = root.0.join("b");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let changed: BTreeSet<String> = [a.to_str().unwrap().to_owned()].into_iter().collect();
    let file = [json!({"program": "pytest", "args": ["tests/test_x.py"]})];
    let narrow = run(
        "x",
        "pytest",
        &["tests/test_x.py"],
        0,
        &a,
        "1 passed in 0.01s",
    );
    let full = run("y", "pytest", &[], 0, &a, "3 passed in 0.02s");
    let found = Evidence::new(std::slice::from_ref(&narrow)).verdict(&changed, &file);
    assert!(found.missing.is_empty());
    assert_eq!(found.status, TestStatus::Partial);
    assert_eq!(
        Evidence::new(&[narrow.clone(), full.clone()])
            .verdict(&changed, &file)
            .status,
        TestStatus::Verified
    );
    // Another file, or a pass before the last change, is not it.
    let other = run(
        "z",
        "pytest",
        &["tests/test_y.py"],
        0,
        &a,
        "1 passed in 0.01s",
    );
    for steps in [
        vec![other, full.clone()],
        vec![narrow, edit(), full.clone()],
    ] {
        let found = Evidence::new(&steps).verdict(&changed, &file);
        assert_eq!(found.missing, ["pytest tests/test_x.py"], "{steps:?}");
    }
    // A requested `cargo test` that passed only in a folder that was not changed is not it;
    // with no changed project, any folder still counts.
    let cargo_asked = [json!({"program": "cargo", "args": ["test"]})];
    let steps = [cargo("c", &[], 0, &b, CARGO_OK), full.clone()];
    let found = Evidence::new(&steps).verdict(&changed, &cargo_asked);
    assert_eq!(
        (found.status, found.missing.clone()),
        (TestStatus::Partial, vec!["cargo test".to_owned()])
    );
    assert_eq!(
        Evidence::new(&steps)
            .verdict(&BTreeSet::new(), &cargo_asked)
            .status,
        TestStatus::Verified
    );
    // The folder the request names decides, when it has one.
    let in_b = [json!({"program": "cargo", "args": ["test"], "cwd": b})];
    assert_eq!(
        Evidence::new(&steps).verdict(&changed, &in_b).status,
        TestStatus::Verified
    );
    let in_a = [json!({"program": "cargo", "args": ["test"], "cwd": a})];
    assert_eq!(
        Evidence::new(&steps)
            .verdict(&BTreeSet::new(), &in_a)
            .status,
        TestStatus::Partial
    );
    // A pass whose only gap is tests ignored by design meets it.
    let ignored = cargo(
        "d",
        &[],
        0,
        &a,
        "test result: ok. 2 passed; 0 failed; 1 ignored",
    );
    let found = Evidence::new(&[ignored.clone(), full.clone()]).verdict(&changed, &cargo_asked);
    assert_eq!(found.status, TestStatus::Verified);
    assert!(found.missing.is_empty());
    // One that skipped more than a pass of it before the last change meets it only partly, and
    // says why.
    let before = cargo("e", &[], 0, &a, CARGO_OK);
    let found = Evidence::new(&[before, edit(), ignored, full]).verdict(&changed, &cargo_asked);
    assert_eq!(found.status, TestStatus::Partial);
    assert_eq!(
        found.note(true, false).as_deref(),
        Some("Partially verified: the tests passed, but 1 more test was skipped than before.")
    );
}

#[test]
fn npm_pre_and_post_hooks_count_as_part_of_the_script() {
    let root = TempDir::in_workspace();
    let pass = cargo("a", &[], 0, &root.0, CARGO_OK);
    std::fs::write(
        root.0.join("package.json"),
        r#"{"scripts": {
            "lint": "eslint .", "prelint": "prettier --write .",
            "check": "tsc --noEmit", "postcheck": "node gen.mjs",
            "typecheck": "tsc --noEmit", "pretypecheck": "eslint .",
            "precheckless": "node gen.mjs"
        }}"#,
    )
    .unwrap();
    for (args, changed) in [
        (&["run", "lint"][..], true),
        (&["run", "check"], true),
        (&["run", "typecheck"], false),
    ] {
        let steps = [pass.clone(), command("npm", args, &root.0)];
        let status = verdict(&steps, &root).status;
        assert_eq!(status != TestStatus::Verified, changed, "{args:?}");
    }
}

#[test]
fn counts_come_from_runner_summary_lines_only() {
    let root = TempDir::in_workspace();
    let status = |output: &str| {
        let steps = [edit(), run("a", "npm", &["test"], 0, &root.0, output)];
        let found = verdict(&steps, &root);
        (found.status, found.ignored)
    };
    // Skips the summary counts are ignored by design: Verified, with the count shown.
    for (output, expected) in [
        // Jasmine.
        ("3 specs, 0 failures", (TestStatus::Verified, 0)),
        (
            "Finished in 0.01 seconds\n3 specs, 0 failures, 1 pending spec",
            (TestStatus::Verified, 1),
        ),
        (
            "2 specs, 0 failures, 2 pending specs",
            (TestStatus::NotVerified, 0),
        ),
        // AVA.
        ("  3 tests passed", (TestStatus::Verified, 0)),
        (
            "  2 tests passed\n  1 test skipped",
            (TestStatus::Verified, 1),
        ),
        // Vitest, jest and mocha.
        (
            " Test Files  1 passed (1)\n      Tests  3 passed | 1 skipped (4)",
            (TestStatus::Verified, 1),
        ),
        (
            "Tests:       1 skipped, 3 passed, 4 total",
            (TestStatus::Verified, 1),
        ),
        ("  3 passing (12ms)\n  1 pending", (TestStatus::Verified, 1)),
        // Coloured pytest output.
        (
            "\u{1b}[32m===== \u{1b}[32m\u{1b}[1m3 passed\u{1b}[0m\u{1b}[32m in 0.12s\u{1b}[0m\u{1b}[32m =====\u{1b}[0m",
            (TestStatus::Verified, 0),
        ),
        // Log lines that only look like counts.
        ("2 passed validation", (TestStatus::NotVerified, 0)),
        (
            "Checked config: 2 passed validation, 0 failed lookups",
            (TestStatus::NotVerified, 0),
        ),
        ("Server says 3 passed checks", (TestStatus::NotVerified, 0)),
    ] {
        assert_eq!(status(output), expected, "{output:?}");
    }
    // Coloured cargo output keeps its counts and names.
    let coloured = "test a::b ... \u{1b}[32mok\u{1b}[0m\n\
                    test result: \u{1b}[32mok\u{1b}[0m. 3 passed; 0 failed; 0 ignored";
    assert_eq!(
        verdict(&[edit(), cargo("b", &[], 0, &root.0, coloured)], &root).status,
        TestStatus::Verified
    );
}

// Tests the project ignores by design (2026-12-17): a full run whose only gap is those ends
// Verified with the count shown, without clearing failures, cut output or filtered runs.

/// `cargo test --workspace` in this repository: several binaries, one ignored test.
const WORKSPACE_PASS: &str =
    "    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.31s
     Running unittests src\\main.rs (target\\debug\\deps\\observatory_app-1a2b3c.exe)

running 3 tests
test chat::a ... ok
test chat::b ... ok
test chat::c ... ok

test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.40s

     Running unittests src\\lib.rs (target\\debug\\deps\\observatory_chats-4d5e6f.exe)

running 2 tests
test store::a ... ok
test store::slow ... ignored, needs a model

test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s

   Doc-tests observatory_chats

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
";

/// The same suite with `-q`: no `Running` lines and no test names.
fn quiet(results: &[(u64, u64, u64)]) -> String {
    results
        .iter()
        .map(|(passed, failed, ignored)| {
            let total = passed + failed + ignored;
            let word = if total == 1 { "test" } else { "tests" };
            let state = if *failed > 0 { "FAILED" } else { "ok" };
            format!(
                "\nrunning {total} {word}\n...\ntest result: {state}. {passed} passed; {failed} failed; \
                 {ignored} ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
            )
        })
        .collect()
}

#[test]
fn a_full_run_whose_only_gap_is_tests_ignored_by_design_is_verified_with_the_count() {
    let root = TempDir::in_workspace();
    let workspace = |id, exit, out: &str| cargo(id, &["--workspace"], exit, &root.0, out);
    let found = verdict(&[edit(), workspace("a", 0, WORKSPACE_PASS)], &root);
    assert_eq!((found.status, found.ignored), (TestStatus::Verified, 1));
    assert_eq!(found.note(true, false), None);
    let saved = Evidence::new(&[edit(), workspace("a", 0, WORKSPACE_PASS)]).json(&found);
    assert_eq!(saved["ignored"], 1);
    // Without ignored tests the saved evidence carries no count.
    let found = verdict(&[edit(), cargo("b", &[], 0, &root.0, CARGO_OK)], &root);
    let saved = Evidence::new(&[edit(), cargo("b", &[], 0, &root.0, CARGO_OK)]).json(&found);
    assert_eq!(
        (found.status, saved.get("ignored")),
        (TestStatus::Verified, None)
    );

    // Other runners' skips by design: pytest skip and xfail, node skip and todo, Go SKIP.
    for (program, args, output, ignored) in [
        (
            "pytest",
            vec![],
            "=== 3 passed, 1 skipped, 1 xfailed in 0.10s ===",
            2,
        ),
        (
            "node",
            vec!["--test"],
            "# tests 5\n# pass 3\n# fail 0\n# skipped 1\n# todo 1",
            2,
        ),
        ("go", vec!["test", "-v", "./..."], GO_VERBOSE_SKIP, 1),
    ] {
        let found = verdict(
            &[edit(), run("p", program, &args, 0, &root.0, output)],
            &root,
        );
        assert_eq!(
            (found.status, found.ignored),
            (TestStatus::Verified, ignored),
            "{output}"
        );
    }
    // Only xfailed tests: none ran.
    let xfail = run("x", "pytest", &[], 0, &root.0, "=== 2 xfailed in 0.10s ===");
    assert_eq!(
        verdict(&[edit(), xfail], &root).status,
        TestStatus::NotVerified
    );

    // Nothing else is weakened: a filtered run, cut output and a skip the summary did not count.
    let filtered = cargo(
        "f",
        &["parser"],
        0,
        &root.0,
        "test result: ok. 3 passed; 0 failed; 1 ignored; 0 measured; 40 filtered out",
    );
    let cut = JsonValue::from(json!({"id": "c", "command": {
        "program": "cargo", "args": ["test", "--workspace"], "cwd": root.0, "launched": true,
        "status": "exited", "exitCode": 0, "stdout": WORKSPACE_PASS, "truncated": true}}));
    let uncounted = run(
        "u",
        "pytest",
        &[],
        0,
        &root.0,
        "skipped 2 slow tests\n3 passed in 0.1s",
    );
    for step in [filtered, cut, uncounted] {
        assert_eq!(
            verdict(&[edit(), step.clone()], &root).status,
            TestStatus::Partial,
            "{step:?}"
        );
    }
}

#[test]
fn more_tests_skipped_than_an_earlier_full_pass_is_partial_with_the_reason() {
    let root = TempDir::in_workspace();
    let pass = |id, ignored| {
        let out = format!("test result: ok. 40 passed; 0 failed; {ignored} ignored; 0 measured");
        cargo(id, &["--workspace"], 0, &root.0, &out)
    };
    let found = verdict(&[pass("a", 1), edit(), pass("b", 3)], &root);
    assert_eq!(found.status, TestStatus::Partial);
    assert_eq!(
        found.note(true, false).as_deref(),
        Some("Partially verified: the tests passed, but 2 more tests were skipped than before.")
    );
    // The same or fewer skips verify; another check's skips are no baseline.
    let found = verdict(&[pass("a", 1), edit(), pass("b", 1)], &root);
    assert_eq!((found.status, found.ignored), (TestStatus::Verified, 1));
    let other = cargo("o", &[], 0, &root.0, CARGO_OK);
    assert_eq!(
        verdict(&[other, edit(), pass("b", 1)], &root).status,
        TestStatus::Verified
    );
    // Options that only change output, caching or the network are the same check, so they are
    // no way around the baseline.
    let out = "test result: ok. 40 passed; 0 failed; 3 ignored; 0 measured";
    for args in [
        &["--workspace", "-q"][..],
        &["--workspace", "--offline", "--locked"],
        &["--all", "--frozen"],
        &["--workspace", "--", "--nocapture"],
    ] {
        let steps = [pass("a", 1), edit(), cargo("v", args, 0, &root.0, out)];
        let found = verdict(&steps, &root);
        assert_eq!(found.status, TestStatus::Partial, "{args:?}");
        assert_eq!(found.more_skipped, 2, "{args:?}");
    }
    // The normalised check: cosmetic and environment options drop out, coverage stays.
    let key = |suite, args: &[&str]| {
        check_words(
            suite,
            &args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        key(
            Suite::Cargo,
            &["--all", "--color", "always", "-q", "--", "--color=never"]
        ),
        key(Suite::Cargo, &["--workspace"])
    );
    assert_ne!(key(Suite::Cargo, &["--release"]), key(Suite::Cargo, &[]));
    assert_eq!(
        key(
            Suite::Pytest,
            &["-q", "-rA", "--tb=short", "--tb", "line", "-v"]
        ),
        key(Suite::Pytest, &[])
    );
    assert_ne!(key(Suite::Pytest, &["-k", "one"]), key(Suite::Pytest, &[]));
    assert_eq!(
        key(
            Suite::Node,
            &["--test-reporter", "spec", "--test-reporter=dot"]
        ),
        key(Suite::Node, &[])
    );
    assert_eq!(key(Suite::Go, &["-v", "./..."]), key(Suite::Go, &["./..."]));
    // A failed run may stop early, so its lower count is no baseline either.
    let fail = cargo("f", &["--workspace"], 101, &root.0, CARGO_FAIL);
    let found = verdict(&[fail, edit(), pass("b", 0)], &root);
    assert_eq!(found.status, TestStatus::Verified);
}

#[test]
fn a_quiet_cargo_rerun_clears_a_failure_when_each_binary_that_ran_ignores_no_more() {
    let root = TempDir::in_workspace();
    let q = |id, exit, results: &[(u64, u64, u64)]| {
        cargo(id, &["--workspace", "-q"], exit, &root.0, &quiet(results))
    };
    // Cargo stopped at the second binary; the ignored test is in the third.
    let fail = q("f", 101, &[(3, 0, 0), (1, 1, 0)]);
    // Matched only by position: `-q` names neither tests nor binaries, so a replaced binary
    // with the same counts would look the same. It passed, but the fix is not confirmed.
    let fixed = q("p", 0, &[(3, 0, 0), (2, 0, 0), (1, 0, 1), (0, 0, 0)]);
    let found = verdict(&[fail.clone(), edit(), fixed], &root);
    assert_eq!(found.status, TestStatus::Partial);
    assert_eq!(
        found.note(true, false).as_deref(),
        Some(
            "Partially verified: cargo test didn't name its tests, so the earlier failure isn't \
             confirmed fixed; run cargo test without -q to confirm."
        )
    );
    // The failing test now ignored, or a binary with other tests at that place: still failed.
    for rerun in [
        q("i", 0, &[(3, 0, 0), (1, 0, 1), (1, 0, 1)]),
        q("t", 0, &[(3, 0, 0), (3, 0, 0), (1, 0, 1)]),
        q("s", 0, &[(3, 0, 1)]),
    ] {
        let steps = [fail.clone(), edit(), rerun];
        assert_eq!(
            verdict(&steps, &root).status,
            TestStatus::Failed,
            "{steps:?}"
        );
    }
    // A binary that started but printed no result (a crash) leaves the binaries unknown.
    let crashed = cargo(
        "c",
        &["--workspace", "-q"],
        101,
        &root.0,
        &format!(
            "{}\nrunning 2 tests\nerror: test failed (exit code: 0xc0000005)",
            quiet(&[(1, 1, 0)])
        ),
    );
    let rerun = q("r", 0, &[(2, 0, 0), (1, 0, 1)]);
    assert_eq!(
        verdict(&[crashed, edit(), rerun], &root).status,
        TestStatus::Failed
    );
    // Cut output never clears.
    let cut = JsonValue::from(json!({"id": "k", "command": {
        "program": "cargo", "args": ["test", "--workspace", "-q"], "cwd": root.0, "launched": true,
        "status": "exited", "exitCode": 0, "truncated": true,
        "stdout": quiet(&[(3, 0, 0), (2, 0, 0), (1, 0, 1)])}}));
    assert_eq!(
        verdict(&[fail, edit(), cut], &root).status,
        TestStatus::Failed
    );
}

#[test]
fn a_rerun_with_running_lines_matches_binaries_by_name() {
    let root = TempDir::in_workspace();
    let fail =
        "     Running unittests src\\main.rs (target\\debug\\deps\\observatory_app-1a2b3c.exe)

running 3 tests
test chat::a ... ok
test chat::b ... FAILED
test chat::c ... ok

test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.40s
";
    let fail = cargo("f", &["--workspace"], 101, &root.0, fail);
    let found = verdict(
        &[
            fail.clone(),
            edit(),
            cargo("p", &["--workspace"], 0, &root.0, WORKSPACE_PASS),
        ],
        &root,
    );
    assert_eq!((found.status, found.ignored), (TestStatus::Verified, 1));
    // Without the names to tell (here the ignored test's line is missing), the binaries decide:
    // the same counts in a binary with another name are not that binary.
    let unnamed = WORKSPACE_PASS.replace("test store::slow ... ignored, needs a model\n", "");
    let steps = [
        fail.clone(),
        edit(),
        cargo("u", &["--workspace"], 0, &root.0, &unnamed),
    ];
    assert_eq!(verdict(&steps, &root).status, TestStatus::Verified);
    let renamed = unnamed.replace("src\\main.rs", "src\\bin\\other.rs");
    let steps = [
        fail,
        edit(),
        cargo("r", &["--workspace"], 0, &root.0, &renamed),
    ];
    assert_eq!(verdict(&steps, &root).status, TestStatus::Failed);
}

/// Real `go test` output. Plain `go test ./...` lists only failures and package lines.
const GO_FAIL: &str = "--- FAIL: TestParse (0.00s)
    parse_test.go:12: got 1, want 2
FAIL
FAIL\texample.com/app/parse\t0.10s
ok  \texample.com/app/store\t0.12s
FAIL
";
const GO_PLAIN_OK: &str = "ok  \texample.com/app/parse\t0.11s
ok  \texample.com/app/store\t0.12s
";
/// `go test -v ./...`: every test with its result.
const GO_VERBOSE_OK: &str = "=== RUN   TestParse
--- PASS: TestParse (0.00s)
PASS
ok  \texample.com/app/parse\t0.11s
=== RUN   TestPut
--- PASS: TestPut (0.00s)
PASS
ok  \texample.com/app/store\t0.12s
";
const GO_VERBOSE_SKIP: &str = "=== RUN   TestA
--- PASS: TestA (0.00s)
=== RUN   TestSlow
    a_test.go:9: slow
--- SKIP: TestSlow (0.00s)
PASS
ok  \texample.com/a\t0.01s
";

fn go(id: &str, args: &[&str], exit: i32, stdout: &str, cwd: &Path) -> JsonValue {
    let mut words = vec!["test"];
    words.extend_from_slice(args);
    run(id, "go", &words, exit, cwd, stdout)
}

#[test]
fn plain_go_test_clears_a_failure_only_partly_because_it_lists_no_skips() {
    let root = TempDir::in_workspace();
    let fail = go("f", &["./..."], 1, GO_FAIL, &root.0);
    let plain = go("p", &["./..."], 0, GO_PLAIN_OK, &root.0);
    // Plain go test reports packages, not tests: a package whose tests were all skipped reads
    // `ok` too, so it verifies only partly, even without a failure.
    let note = "Partially verified: go test doesn't list skipped tests; run go test -v ./... to \
                confirm.";
    let found = verdict(&[edit(), plain.clone()], &root);
    assert_eq!(found.status, TestStatus::Partial);
    assert_eq!(found.note(true, false).as_deref(), Some(note));
    // After one, the failing test may since have been given t.Skip(): plain output cannot tell.
    let found = verdict(&[fail.clone(), edit(), plain.clone()], &root);
    assert_eq!(found.status, TestStatus::Partial);
    assert_eq!(
        found.note(true, false).as_deref(),
        Some(
            "Partially verified: go test doesn't list skipped tests; run go test -v ./... to \
             confirm."
        )
    );
    // `go test -v ./...` is a full run that lists each test: the failing one passing verifies,
    // also after the plain rerun, and a skip elsewhere is shown with the result.
    let verbose = go("v", &["-v", "./..."], 0, GO_VERBOSE_OK, &root.0);
    assert_eq!(
        verdict(&[fail.clone(), edit(), verbose.clone()], &root).status,
        TestStatus::Verified
    );
    assert_eq!(
        verdict(&[fail.clone(), edit(), plain, verbose], &root).status,
        TestStatus::Verified
    );
    let other_skipped = GO_VERBOSE_OK.replace(
        "PASS\nok  \texample.com/app/store",
        "=== RUN   TestSlow\n--- SKIP: TestSlow (0.00s)\nPASS\nok  \texample.com/app/store",
    );
    let found = verdict(
        &[
            fail.clone(),
            edit(),
            go("o", &["./...", "-v"], 0, &other_skipped, &root.0),
        ],
        &root,
    );
    assert_eq!((found.status, found.ignored), (TestStatus::Verified, 1));
    // The failing test skipped, or a test of that name skipped in its package, stays failed.
    let skipped = GO_VERBOSE_OK.replace(
        "--- PASS: TestParse",
        "    parse_test.go:5: flaky\n--- SKIP: TestParse",
    );
    assert_eq!(
        verdict(
            &[
                fail,
                edit(),
                go("s", &["-v", "./..."], 0, &skipped, &root.0)
            ],
            &root
        )
        .status,
        TestStatus::Failed
    );
    // A package that did not build ran no tests, so a plain rerun clears it (and still verifies
    // only partly).
    let build = go(
        "b",
        &["./..."],
        1,
        "# example.com/app/parse\nparse/parse.go:3:1: syntax error: unexpected }\n\
         FAIL\texample.com/app/parse [build failed]\nFAIL\n",
        &root.0,
    );
    let plain = go("p", &["./..."], 0, GO_PLAIN_OK, &root.0);
    let found = verdict(&[build.clone(), edit(), plain], &root);
    assert_eq!(found.note(true, false).as_deref(), Some(note));
    let verbose = go("v", &["-v", "./..."], 0, GO_VERBOSE_OK, &root.0);
    assert_eq!(
        verdict(&[build, edit(), verbose], &root).status,
        TestStatus::Verified
    );
}

#[test]
fn a_cargo_test_binary_that_crashed_is_not_a_build_error() {
    let root = TempDir::in_workspace();
    let crash = cargo(
        "c",
        &[],
        101,
        &root.0,
        "     Running unittests src\\lib.rs (target\\debug\\deps\\app-1a2b.exe)

running 3 tests
test a ... ok
error: test failed, to rerun pass `--lib`

Caused by:
  process didn't exit successfully: `target\\debug\\deps\\app-1a2b.exe` (exit code: 0xc0000409)
",
    );
    let ignored = "     Running unittests src\\lib.rs (target\\debug\\deps\\app-1a2b.exe)

running 3 tests
test a ... ok
test b ... ignored
test c ... ok

test result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s
";
    let rerun = cargo("r", &[], 0, &root.0, ignored);
    assert_eq!(
        verdict(&[crash, edit(), rerun.clone()], &root).status,
        TestStatus::Failed
    );
    // A build error ran no tests, so the same rerun verifies with its ignored test.
    let build = cargo(
        "e",
        &[],
        101,
        &root.0,
        "error[E0425]: cannot find value `x` in this scope\nerror: could not compile `app`",
    );
    let found = verdict(&[build, edit(), rerun], &root);
    assert_eq!((found.status, found.ignored), (TestStatus::Verified, 1));
}

#[test]
fn unittest_expected_failures_count_as_ignored() {
    let root = TempDir::in_workspace();
    let unittest = |id, exit, summary: &str| {
        let out = format!(
            "..x\n{}\nRan 3 tests in 0.001s\n\n{summary}\n",
            "-".repeat(70)
        );
        run(id, "python", &["-m", "unittest"], exit, &root.0, &out)
    };
    let found = verdict(
        &[edit(), unittest("x", 0, "OK (expected failures=1)")],
        &root,
    );
    assert_eq!((found.status, found.ignored), (TestStatus::Verified, 1));
    let found = verdict(
        &[
            edit(),
            unittest(
                "y",
                0,
                "OK (skipped=1, expected failures=1, unexpected successes=1)",
            ),
        ],
        &root,
    );
    // All three ran as skips or expected outcomes: none passed.
    assert_eq!(found.status, TestStatus::NotVerified);
    assert_eq!(
        found.note(true, false).as_deref(),
        Some("Not verified: python -m unittest skipped every test.")
    );
    // Compared with an earlier pass, and no way to clear a failure.
    let found = verdict(
        &[
            unittest("a", 0, "OK"),
            edit(),
            unittest("b", 0, "OK (expected failures=1)"),
        ],
        &root,
    );
    assert_eq!((found.status, found.more_skipped), (TestStatus::Partial, 1));
    let found = verdict(
        &[
            unittest("f", 1, "FAILED (failures=1)"),
            edit(),
            unittest("b", 0, "OK (expected failures=1)"),
        ],
        &root,
    );
    assert_eq!(found.status, TestStatus::Failed);
}

#[test]
fn a_clean_variant_does_not_hide_a_run_that_skipped_more() {
    let root = TempDir::in_workspace();
    let pass = |id, args: &[&str], ignored| {
        let out = format!("test result: ok. 40 passed; 0 failed; {ignored} ignored; 0 measured");
        cargo(id, args, 0, &root.0, &out)
    };
    // The brief's case: an edit adds #[ignore], then a quiet rerun.
    let found = verdict(&[pass("a", &[], 0), edit(), pass("b", &["-q"], 1)], &root);
    assert_eq!((found.status, found.more_skipped), (TestStatus::Partial, 1));
    // A wider check with no baseline of its own does not make up for it.
    let steps = [
        pass("a", &[], 0),
        edit(),
        pass("b", &[], 1),
        pass("w", &["--workspace"], 1),
    ];
    let found = verdict(&steps, &root);
    assert_eq!((found.status, found.more_skipped), (TestStatus::Partial, 1));
    // Once the extra skip goes away, any variant of the check shows it.
    let mut steps = steps.to_vec();
    steps.push(pass("c", &["--offline", "-q"], 0));
    let found = verdict(&steps, &root);
    assert_eq!((found.status, found.ignored), (TestStatus::Verified, 1));
    // A requested check follows the same rule.
    let asked = [json!({"program": "cargo", "args": ["test"]})];
    let steps = [
        pass("a", &[], 0),
        edit(),
        pass("b", &["-q"], 1),
        pass("c", &["--offline"], 1),
    ];
    let found = Evidence::new(&steps).verdict(&projects(&root), &asked);
    assert_eq!((found.status, found.more_skipped), (TestStatus::Partial, 1));
}

#[test]
fn only_a_pass_on_the_failures_own_files_is_a_skip_baseline() {
    let root = TempDir::in_workspace();
    let pass = |id, ignored| {
        let out = format!(
            "test a::slow ... ignored\ntest result: ok. 40 passed; 0 failed; {ignored} ignored; \
             0 measured"
        );
        cargo(id, &[], 0, &root.0, &out)
    };
    let fail = cargo("f", &[], 101, &root.0, CARGO_FAIL);
    // An old pass with one ignored test does not let the failing test be ignored later.
    let steps = [pass("a", 1), edit(), fail.clone(), edit(), pass("b", 1)];
    assert_eq!(verdict(&steps, &root).status, TestStatus::Failed);
    // A pass on the same files as the failure, before it, does.
    let steps = [edit(), pass("a", 1), fail, edit(), pass("b", 1)];
    let found = verdict(&steps, &root);
    assert_eq!((found.status, found.ignored), (TestStatus::Verified, 1));
}

// Final review (2026-12-17) F1: Verified needs a positive pass count from a complete summary in
// the runner's own format, and no failure count.

#[test]
fn a_run_with_no_passing_tests_is_never_verified() {
    let root = TempDir::in_workspace();
    let node_skipped = "ℹ tests 1\nℹ suites 0\nℹ pass 0\nℹ fail 0\nℹ cancelled 0\nℹ skipped 1\n\
                        ℹ todo 0\nℹ duration_ms 41.2";
    let unittest_skipped = "s\n----------------------------------------------------------------------\n\
                            Ran 1 test in 0.000s\n\nOK (skipped=1)";
    let go_skipped = "=== RUN   TestSlow\n    a_test.go:9: slow\n--- SKIP: TestSlow (0.00s)\nPASS\n\
                      ok  \texample.com/a\t0.01s";
    for (program, args, output) in [
        ("node", &["--test"][..], node_skipped),
        ("python", &["-m", "unittest"], unittest_skipped),
        ("go", &["test", "-v", "./..."], go_skipped),
    ] {
        let found = verdict(
            &[edit(), run("a", program, args, 0, &root.0, output)],
            &root,
        );
        assert_eq!(found.status, TestStatus::NotVerified, "{program}");
        assert!(
            found
                .note(true, false)
                .unwrap()
                .ends_with(" skipped every test."),
            "{program}"
        );
    }
    // A Go package of skips next to one with a pass: the pass verifies, the skip is shown.
    let mixed = format!(
        "{go_skipped}\n=== RUN   TestPut\n--- PASS: TestPut (0.00s)\nPASS\nok  \texample.com/b\t0.01s"
    );
    let found = verdict(
        &[edit(), go("v", &["-v", "./..."], 0, &mixed, &root.0)],
        &root,
    );
    assert_eq!((found.status, found.ignored), (TestStatus::Verified, 1));
    // Node's "tests" counts the skipped test: only "pass" counts as passing.
    let node_one = "ℹ tests 2\nℹ pass 1\nℹ fail 0\nℹ skipped 1";
    let found = verdict(
        &[edit(), run("b", "node", &["--test"], 0, &root.0, node_one)],
        &root,
    );
    assert_eq!((found.status, found.ignored), (TestStatus::Verified, 1));
}

#[test]
fn a_summary_with_a_failure_or_a_missing_count_never_passes() {
    let root = TempDir::in_workspace();
    // A package script that swallows its runner's exit code.
    for output in [
        "Tests:       1 failed, 2 passed, 3 total",
        "  2 passing (10ms)\n  1 failing",
        "=== 1 failed, 2 passed in 0.12s ===",
        "ℹ tests 3\nℹ pass 2\nℹ fail 1",
    ] {
        let found = verdict(
            &[edit(), run("a", "npm", &["test"], 0, &root.0, output)],
            &root,
        );
        assert_eq!(found.status, TestStatus::Failed, "{output:?}");
        assert_eq!(
            found.note(true, false).as_deref(),
            Some("Not verified: npm test failed."),
            "{output:?}"
        );
    }
    // Cargo counts are never assumed: a line without them shows no result.
    for output in [
        "test result: unavailable",
        "test result: ok. 3 passed",
        "test result: ok. 3 passed; 0 failed",
        "running 3 tests\n...\ntest result: ok.",
    ] {
        let found = verdict(&[edit(), cargo("c", &[], 0, &root.0, output)], &root);
        assert_eq!(found.status, TestStatus::NotVerified, "{output:?}");
        assert_eq!(
            found.unconfirmed,
            [("cargo test".to_owned(), false)],
            "{output:?}"
        );
    }
    // One broken binary summary next to good ones still leaves the counts unknown.
    let broken = format!("{CARGO_OK}\ntest result: unavailable");
    assert_eq!(
        verdict(&[edit(), cargo("d", &[], 0, &root.0, &broken)], &root).status,
        TestStatus::NotVerified
    );
    // Each runner's own format: cargo's summary under `npm test` or `pytest` is not theirs.
    for (program, args) in [
        ("npm", &["test"][..]),
        ("pytest", &[]),
        ("node", &["--test"]),
    ] {
        let found = verdict(
            &[edit(), run("e", program, args, 0, &root.0, CARGO_OK)],
            &root,
        );
        assert_eq!(found.status, TestStatus::NotVerified, "{program}");
    }
    let go_like = "ok  \texample.com/a\t0.01s";
    assert_eq!(
        verdict(
            &[edit(), run("f", "npm", &["test"], 0, &root.0, go_like)],
            &root
        )
        .status,
        TestStatus::NotVerified
    );
    // Node needs both its pass and fail counts.
    assert_eq!(
        verdict(
            &[
                edit(),
                run("g", "node", &["--test"], 0, &root.0, "# tests 4\n# pass 4")
            ],
            &root
        )
        .status,
        TestStatus::NotVerified
    );
}

#[test]
fn cut_output_passes_only_on_counts_it_still_shows() {
    let root = TempDir::in_workspace();
    let cut = |id: &str, stdout: &str| {
        JsonValue::from(json!({"id": id, "command": {
            "program": "cargo", "args": ["test"], "cwd": root.0, "launched": true,
            "status": "exited", "exitCode": 0, "stdout": stdout, "truncated": true}}))
    };
    let found = verdict(&[edit(), cut("a", "   Compiling app v0.1.0\n")], &root);
    assert_eq!(found.status, TestStatus::NotVerified);
    assert_eq!(
        found.note(true, false).as_deref(),
        Some(
            "Not verified: cargo test succeeded, but its output was cut short before the test counts."
        )
    );
    // Passes it shows are real, but the rest is unknown: partly verified.
    let found = verdict(&[edit(), cut("b", CARGO_OK)], &root);
    assert_eq!(found.status, TestStatus::Partial);
}

// Final review F2: a known failure stays open until a rerun shows that test passing or provably
// run.

#[test]
fn a_failed_test_named_as_skipped_later_is_never_cleared_by_counts() {
    let root = TempDir::in_workspace();
    let status = |steps: &[JsonValue]| verdict(steps, &root).status;
    // A fails, B is ignored, C passes; then A is ignored and B and C pass: one ignored each time.
    let before = "running 3 tests\ntest a ... ok\ntest b ... ignored\ntest c ... ok\n\n\
                  test result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out";
    let fail = "running 3 tests\ntest a ... FAILED\ntest b ... ignored\ntest c ... ok\n\n\
                test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out";
    let swapped = "running 3 tests\ntest a ... ignored\ntest b ... ok\ntest c ... ok\n\n\
                   test result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out";
    let fail = cargo("f", &[], 101, &root.0, fail);
    let swapped = cargo("s", &[], 0, &root.0, swapped);
    assert_eq!(
        status(&[fail.clone(), edit(), swapped.clone()]),
        TestStatus::Failed
    );
    // Not even with a successful baseline on the failure's files that ignored as many.
    let baseline = cargo("b", &[], 0, &root.0, before);
    assert_eq!(
        status(&[edit(), baseline.clone(), fail.clone(), edit(), swapped]),
        TestStatus::Failed
    );
    // The fix itself verifies.
    assert_eq!(
        status(&[baseline, fail, edit(), cargo("p", &[], 0, &root.0, before)]),
        TestStatus::Verified
    );
    // The same exchange in verbose Go.
    let go_fail = "=== RUN   TestA\n--- FAIL: TestA (0.00s)\n=== RUN   TestB\n--- SKIP: TestB (0.00s)\n\
                   === RUN   TestC\n--- PASS: TestC (0.00s)\nFAIL\nFAIL\texample.com/a\t0.01s\nFAIL";
    let go_swapped = "=== RUN   TestA\n--- SKIP: TestA (0.00s)\n=== RUN   TestB\n--- PASS: TestB (0.00s)\n\
                      === RUN   TestC\n--- PASS: TestC (0.00s)\nPASS\nok  \texample.com/a\t0.01s";
    assert_eq!(
        status(&[
            go("f", &["-v", "./..."], 1, go_fail, &root.0),
            edit(),
            go("s", &["-v", "./..."], 0, go_swapped, &root.0),
        ]),
        TestStatus::Failed
    );
}

#[test]
fn equal_skip_counts_do_not_clear_when_other_tests_are_skipped() {
    let root = TempDir::in_workspace();
    // A binary crashed, so the failing test is unknown; the run before it named its ignored test.
    let crashed = "running 2 tests\ntest b ... ignored\ntest c ... ok\n\n\
                   test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out\n\n\
                   running 2 tests\nerror: test failed (exit code: 0xc0000005)";
    let fail = cargo("f", &[], 101, &root.0, crashed);
    let rerun = |ignored: &str| {
        let out = format!(
            "running 2 tests\ntest {ignored} ... ignored\ntest c ... ok\n\n\
             test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out\n\n\
             running 2 tests\ntest d ... ok\ntest e ... ok\n\n\
             test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
        );
        cargo("r", &[], 0, &root.0, &out)
    };
    assert_eq!(
        verdict(&[fail.clone(), edit(), rerun("x")], &root).status,
        TestStatus::Failed
    );
    let found = verdict(&[fail, edit(), rerun("b")], &root);
    assert_eq!((found.status, found.ignored), (TestStatus::Verified, 1));
}

#[test]
fn a_rerun_that_leaves_tests_out_does_not_clear_a_failure() {
    let root = TempDir::in_workspace();
    let fail = run(
        "f",
        "pytest",
        &[],
        1,
        &root.0,
        "FAILED tests/test_a.py::test_x - assert 1 == 2\n=== 1 failed, 1 passed in 0.10s ===",
    );
    // Discovery settings changed: the same command now deselects a test.
    let deselected = run(
        "d",
        "pytest",
        &[],
        0,
        &root.0,
        "=== 1 passed, 1 deselected in 0.05s ===",
    );
    let node = run(
        "n",
        "node",
        &["--test"],
        0,
        &root.0,
        "# tests 2\n# pass 2\n# fail 0",
    );
    assert_eq!(
        verdict(&[fail.clone(), edit(), deselected, node.clone()], &root).status,
        TestStatus::Failed
    );
    // Unless the selection shows the failing test passing.
    let named = run(
        "v",
        "pytest",
        &["-v"],
        0,
        &root.0,
        "tests/test_a.py::test_x PASSED [100%]\n=== 1 passed, 1 deselected in 0.05s ===",
    );
    assert_eq!(
        verdict(&[fail.clone(), edit(), named.clone()], &root).status,
        TestStatus::Partial
    );
    assert_eq!(
        verdict(&[fail, edit(), named, node], &root).status,
        TestStatus::Verified
    );
}

/// Cargo as the app stores it: `Running` and `Doc-tests` lines on stderr, results on stdout.
fn cargo_split(id: &str, args: &[&str], exit: i32, cwd: &Path, combined: &str) -> JsonValue {
    let (stderr, stdout): (Vec<&str>, Vec<&str>) =
        combined.lines().partition(|line| cargo_label(line.trim()));
    let mut words = vec!["test"];
    words.extend_from_slice(args);
    JsonValue::from(json!({
        "id": id,
        "command": {"program": "cargo", "args": words, "cwd": cwd, "launched": true,
                    "status": "exited", "exitCode": exit, "stdout": stdout.join("\n"),
                    "stderr": format!("   Compiling app v0.1.0\n{}", stderr.join("\n"))}
    }))
}

const WORKSPACE_FAIL: &str =
    "     Running unittests src\\main.rs (target\\debug\\deps\\observatory_app-1a2b3c.exe)

running 3 tests
test chat::a ... ok
test chat::b ... FAILED
test chat::c ... ok

test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.40s
";

#[test]
fn cargo_binaries_on_separate_streams_are_matched_by_their_running_lines() {
    let root = TempDir::in_workspace();
    let status = |steps: &[JsonValue]| verdict(steps, &root).status;
    let fail = cargo_split("f", &["--workspace"], 101, &root.0, WORKSPACE_FAIL);
    // The labels go back before their binaries: names and binaries match across runs.
    let summary = Summary::of(
        &fail
            .as_object()
            .unwrap()
            .get("command")
            .unwrap()
            .to_serde_json(),
        Suite::Cargo,
    );
    assert!(
        summary
            .names
            .failed
            .iter()
            .all(|name| name.starts_with("Running unittests src\\main.rs")),
        "{:?}",
        summary.names.failed
    );
    let pass = cargo_split("p", &["--workspace"], 0, &root.0, WORKSPACE_PASS);
    let found = verdict(&[fail.clone(), edit(), pass], &root);
    assert_eq!((found.status, found.ignored), (TestStatus::Verified, 1));
    // A replaced binary with the same totals is not the failing one.
    let unnamed = WORKSPACE_PASS.replace("test store::slow ... ignored, needs a model\n", "");
    let renamed = unnamed.replace("src\\main.rs", "src\\bin\\other.rs");
    assert_eq!(
        status(&[
            fail.clone(),
            edit(),
            cargo_split("r", &["--workspace"], 0, &root.0, &renamed)
        ]),
        TestStatus::Failed
    );
    // When the labels cannot be lined up with the results, nothing is guessed: the binaries are
    // matched by position only, which verifies only partly.
    let lost = JsonValue::from(json!({"id": "l", "command": {
        "program": "cargo", "args": ["test", "--workspace"], "cwd": root.0, "launched": true,
        "status": "exited", "exitCode": 0,
        "stdout": unnamed.lines().filter(|l| !cargo_label(l.trim())).collect::<Vec<_>>().join("\n"),
        "stderr": "     Running unittests src\\main.rs (target\\debug\\deps\\observatory_app-1a2b3c.exe)"}}));
    let found = verdict(&[fail, edit(), lost], &root);
    assert_eq!(found.status, TestStatus::Partial);
    assert_eq!(found.doubt, Some(Doubt::CargoNames));
}

#[test]
fn workspace_membership_comes_from_the_members_and_exclude_lists() {
    let root = TempDir::in_workspace();
    let member = root.0.join("packages").join("api");
    std::fs::create_dir_all(&member).unwrap();
    std::fs::write(member.join("Cargo.toml"), "[package]\nname = \"api\"\n").unwrap();
    let fail = cargo("f", &[], 101, &member, CARGO_FAIL);
    let whole = cargo("w", &["--workspace"], 0, &root.0, CARGO_OK);
    let status = |manifest: &str| {
        std::fs::write(root.0.join("Cargo.toml"), manifest).unwrap();
        verdict(&[fail.clone(), whole.clone()], &root).status
    };
    for (manifest, cleared) in [
        // Comments, spacing and arrays over several lines.
        (
            "[workspace] # the app\nmembers = [\n  \"packages/api\", # the API\n]\nresolver = \"3\"\n",
            true,
        ),
        ("[ workspace ]\nmembers = [\"packages/*\"]\n", true),
        ("[workspace]\nmembers = ['./packages/api/']\n", true),
        // Not a member, or excluded.
        ("[workspace]\nmembers = [\"crates/*\"]\n", false),
        (
            "[workspace]\nmembers = [\"packages/*\"]\nexclude = [\"packages/api\"] # old\n",
            false,
        ),
        (
            "[workspace]\nmembers = [\"packages/*\"]\nexclude = [\"packages\"]\n",
            false,
        ),
        // Excluding another folder no longer hides every member.
        (
            "[workspace]\nmembers = [\"packages/*\"]\nexclude = [\"bench/work\"]\n",
            true,
        ),
        // Written in a way this does not read: unproven.
        ("workspace.members = [\"packages/api\"]\n", false),
        ("[workspace]\nmembers = [\"packages/{api,web}\"]\n", false),
        ("[workspace]\nmembers = [\"packages/api\"", false),
    ] {
        assert_eq!(
            status(manifest) == TestStatus::Verified,
            cleared,
            "{manifest}"
        );
    }
    // A folder with no manifest of its own belongs to the root package, if there is one.
    let loose = root.0.join("tools");
    std::fs::create_dir_all(&loose).unwrap();
    let fail = cargo("f", &[], 101, &loose, CARGO_FAIL);
    for (manifest, cleared) in [
        (
            "[package]\nname = \"root\"\n\n[workspace]\nmembers = [\"packages/*\"]\n",
            true,
        ),
        ("[workspace]\nmembers = [\"packages/*\"]\n", false),
    ] {
        std::fs::write(root.0.join("Cargo.toml"), manifest).unwrap();
        let found = verdict(&[fail.clone(), whole.clone()], &root).status;
        assert_eq!(found == TestStatus::Verified, cleared, "{manifest}");
    }
}

#[test]
fn refused_tests_and_failures_in_removed_folders_stay_visible() {
    let root = TempDir::in_workspace();
    let refused = JsonValue::from(json!({"id": "d", "command": {
        "program": "npm", "args": ["test"], "cwd": root.0, "launched": false}}));
    let pass = cargo("p", &[], 0, &root.0, CARGO_OK);
    let steps = [edit(), refused, pass];
    let evidence = Evidence::new(&steps);
    // The refused step is left to the chat view, which says it didn't run.
    assert_eq!(
        evidence.json(&evidence.verdict(&projects(&root), &[]))["ids"],
        json!(["p"])
    );
    // A failure in a folder removed since keeps its recorded path.
    let a = root.0.join("a");
    let b = root.0.join("b");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let changed: BTreeSet<String> = [a.to_str().unwrap().to_owned()].into_iter().collect();
    let failed_in_b = cargo("x", &[], 101, &b, CARGO_FAIL);
    std::fs::remove_dir_all(&b).unwrap();
    let steps = [edit(), failed_in_b, cargo("y", &[], 0, &a, CARGO_OK)];
    let evidence = Evidence::new(&steps);
    let found = evidence.verdict(&changed, &[]);
    assert_eq!(found.status, TestStatus::Failed);
    assert_eq!(
        found.note(true, false).as_deref(),
        Some("Not verified: cargo test in b failed.")
    );
    assert_eq!(evidence.json(&found)["ids"], json!(["x", "y"]));
}

#[test]
fn a_requested_check_follows_its_runs_in_order() {
    let root = TempDir::in_workspace();
    let asked = [json!({"program": "pytest", "args": []})];
    let pass = run("a", "pytest", &[], 0, &root.0, "=== 3 passed in 0.01s ===");
    let empty = run(
        "b",
        "pytest",
        &[],
        0,
        &root.0,
        "collected 0 items\n\n=== no tests ran in 0.01s ===",
    );
    let node = run(
        "c",
        "node",
        &["--test"],
        0,
        &root.0,
        "# tests 2\n# pass 2\n# fail 0",
    );
    let found = Evidence::new(&[edit(), pass.clone(), empty.clone(), node.clone()])
        .verdict(&projects(&root), &asked);
    assert_eq!(found.missing, ["pytest"]);
    assert_eq!(found.status, TestStatus::Partial);
    // A pass after the empty run meets it again.
    let found = Evidence::new(&[edit(), empty, node, pass]).verdict(&projects(&root), &asked);
    assert_eq!(found.status, TestStatus::Verified);
}

#[test]
fn package_test_hooks_that_may_change_files_count_as_changes() {
    let root = TempDir::in_workspace();
    let earlier = cargo("c", &[], 0, &root.0, CARGO_OK);
    let npm = run(
        "n",
        "npm",
        &["test"],
        0,
        &root.0,
        "Tests:       3 passed, 3 total",
    );
    let status = |scripts: &str| {
        std::fs::write(
            root.0.join("package.json"),
            format!("{{\"scripts\": {scripts}}}"),
        )
        .unwrap();
        let found = verdict(&[edit(), earlier.clone(), npm.clone()], &root);
        (found.status, found.note(true, false))
    };
    // posttest rewrites files after the tests ran: neither pass is current.
    assert_eq!(
        status(r#"{"test": "jest", "posttest": "node fix.mjs"}"#),
        (
            TestStatus::NotVerified,
            Some("Not verified: a command that may have changed files ran after the tests.".into())
        )
    );
    // pretest runs before the tests: the npm test pass is current, the earlier cargo one not.
    let requested = json!({"program": "cargo", "args": ["test"], "cwd": root.0});
    std::fs::write(
        root.0.join("package.json"),
        r#"{"scripts": {"test": "jest", "pretest": "node gen.mjs"}}"#,
    )
    .unwrap();
    let evidence = Evidence::new(&[edit(), earlier.clone(), npm.clone()]);
    assert_eq!(
        evidence.verdict(&projects(&root), &[]).status,
        TestStatus::Verified
    );
    assert_eq!(evidence.passes(&requested), 0);
    // Read-only hooks, or none, change nothing.
    for scripts in [
        r#"{"test": "jest", "pretest": "eslint ."}"#,
        r#"{"test": "jest"}"#,
    ] {
        assert_eq!(status(scripts).0, TestStatus::Verified, "{scripts}");
        let evidence = Evidence::new(&[edit(), earlier.clone(), npm.clone()]);
        assert_eq!(evidence.passes(&requested), 1, "{scripts}");
    }
}

/// Final review F2, any runner: matching skip counts clear an earlier failure only when every
/// skipped test is named, because the skipped one could be the test that failed.
#[test]
fn a_rerun_with_unnamed_skips_does_not_confirm_a_failure_fixed() {
    let root = TempDir::in_workspace();
    let fail = run(
        "a",
        "pytest",
        &[],
        1,
        &root.0,
        "FAILED t.py::test_a\n=== 1 failed, 1 passed, 1 skipped in 0.1s ===",
    );
    let pass = run(
        "b",
        "pytest",
        &[],
        0,
        &root.0,
        "=== 2 passed, 1 skipped in 0.1s ===",
    );
    let v = verdict(&[fail.clone(), edit(), pass], &root);
    assert_eq!(v.status, TestStatus::Partial);
    assert!(
        v.note(true, false)
            .unwrap()
            .contains("didn't name its skipped tests"),
        "{:?}",
        v.note(true, false)
    );
    // With nothing skipped the rerun ran every test, so it clears the failure.
    let clean = run("c", "pytest", &[], 0, &root.0, "=== 3 passed in 0.1s ===");
    assert_eq!(
        verdict(&[fail, edit(), clean], &root).status,
        TestStatus::Verified
    );
}

/// Final review F1: a test file that failed to load is a failure even when every test that
/// ran passed and the script swallowed the exit code (`jest || true`).
#[test]
fn a_failed_test_file_is_a_failure_even_with_exit_code_zero() {
    let root = TempDir::in_workspace();
    for (program, args, out) in [
        (
            "npm",
            &["test"][..],
            "Test Suites: 1 failed, 1 passed, 2 total\nTests:       4 passed, 4 total",
        ),
        (
            "npm",
            &["test"][..],
            " Test Files  1 failed | 1 passed (2)\n      Tests  4 passed (4)",
        ),
        (
            "npm",
            &["test"][..],
            " Test Files  1 passed (1)\n      Tests  4 passed (4)\n     Errors  1 error",
        ),
    ] {
        let step = run("a", program, args, 0, &root.0, out);
        assert_ne!(
            verdict(&[edit(), step], &root).status,
            TestStatus::Verified,
            "{out}"
        );
    }
    let ok = run(
        "b",
        "npm",
        &["test"],
        0,
        &root.0,
        "Test Suites: 2 passed, 2 total\nTests:       4 passed, 4 total",
    );
    assert_eq!(verdict(&[edit(), ok], &root).status, TestStatus::Verified);
}
