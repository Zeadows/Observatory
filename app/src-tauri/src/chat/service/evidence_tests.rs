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
    Evidence::new(steps).verdict(&projects(root), None)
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
        json!({"ids": ["a", "b"], "open": [{"check": "cargo test", "state": "failed"}]})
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
    // Output that shows no counts is not treated as empty.
    assert_eq!(
        verdict(&[run("a", "npm", &["test"], 0, &root.0, "done")], &root).status,
        TestStatus::Verified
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
        evidence.verdict(&projects(&root), Some(&requested)).status,
        TestStatus::Partial
    );
    let mut at_root = requested.clone();
    at_root["cwd"] = json!(cwd);
    assert!(!evidence.ran(&at_root));
    assert_eq!(evidence.passes(&at_root), 0);
    let evidence = Evidence::new(&[plain, wide]);
    assert_eq!(
        evidence.verdict(&projects(&root), Some(&requested)).status,
        TestStatus::Verified
    );
    assert!(evidence.ran(&at_root));
    assert_eq!(evidence.passes(&at_root), 1);
    // A different runner than the one asked for is not the check either.
    let node = Evidence::new(&[run("c", "node", &["--test"], 0, &root.0, "# tests 2")]);
    assert_eq!(
        node.verdict(&projects(&root), Some(&requested)).status,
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
        ("npm", &["run", "typecheck"], false),
        ("npm", &["run", "lint"], false),
        ("pnpm", &["lint"], false),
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
