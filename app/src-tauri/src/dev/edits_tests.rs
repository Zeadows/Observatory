//! H2: the write tools, checkpoints and undo, on synthetic folders under `target/test-tmp` only.

use super::*;
use crate::test_support::{TempDir, junction_or_skip};
use std::fs;
use std::path::PathBuf;

const CHAT: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";
const TASK: &str = "00000000000000a1";

struct Ws {
    _root: TempDir,
    proj: PathBuf,
    outside: PathBuf,
    store: CheckpointStore,
}

fn ws() -> Ws {
    let root = TempDir::in_workspace();
    let proj = root.0.join("proj");
    let outside = root.0.join("outside");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(
        proj.join("src").join("app.py"),
        "def add(a, b):\n    return a - b\n\n\ndef twice(x):\n    return add(x, x)\n",
    )
    .unwrap();
    fs::write(outside.join("keep.txt"), "outside\n").unwrap();
    let store = CheckpointStore::new(root.0.join("data").join("checkpoints"));
    Ws {
        _root: root,
        proj,
        outside,
        store,
    }
}

impl Ws {
    fn folders(&self) -> Vec<String> {
        vec![self.proj.display().to_string()]
    }

    fn ctx(&self) -> TaskCtx<'_> {
        TaskCtx {
            store: &self.store,
            chat: CHAT,
            task: TASK,
            cancel: None,
        }
    }

    /// Plans and applies one call; the result text or the refusal.
    fn run(&self, tool: &str, args: Value) -> Result<String, String> {
        let p = plan(&self.folders(), tool, &args)?;
        let done = apply(&p, &self.folders(), &self.ctx());
        match done.error {
            Some(e) => Err(e),
            None => Ok(p.done_text),
        }
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.proj.join(rel)).unwrap()
    }

    fn undo_all(&self) -> UndoReport {
        undo(&self.store, &self.folders(), CHAT, TASK, None).unwrap()
    }
}

#[test]
fn write_file_creates_and_undo_removes() {
    let w = ws();
    let out = w
        .run(
            "write_file",
            json!({ "path": "notes.txt", "content": "one\ntwo\n" }),
        )
        .unwrap();
    assert!(out.starts_with("Created "), "{out}");
    assert_eq!(w.read("notes.txt"), "one\ntwo\n");
    let task = w.store.task(TASK).unwrap().unwrap();
    assert_eq!(task.steps[0].kind, StepKind::Create);
    let r = w.undo_all();
    assert_eq!(r.undone, vec![1]);
    assert!(!w.proj.join("notes.txt").exists());
}

#[test]
fn write_file_makes_missing_folders_and_undo_removes_them_too() {
    let w = ws();
    let p = plan(
        &w.folders(),
        "write_file",
        &json!({ "path": "pkg/sub/mod.py", "content": "x = 1\n" }),
    )
    .unwrap();
    assert_eq!(p.new_folders.len(), 2);
    assert_eq!(p.kind, "create");
    let done = apply(&p, &w.folders(), &w.ctx());
    assert!(done.error.is_none(), "{:?}", done.error);
    assert_eq!(done.steps, vec![1, 2, 3]);
    assert_eq!(w.read("pkg/sub/mod.py"), "x = 1\n");
    let r = w.undo_all();
    assert_eq!(r.undone, vec![3, 2, 1]);
    assert!(!w.proj.join("pkg").exists());
}

#[test]
fn edit_file_replaces_one_exact_block_and_undo_puts_it_back() {
    let w = ws();
    let before = w.read("src/app.py");
    let out = w
        .run(
            "edit_file",
            json!({ "path": "src/app.py", "old_text": "return a - b", "new_text": "return a + b" }),
        )
        .unwrap();
    assert!(out.contains("at line 2"), "{out}");
    assert!(w.read("src/app.py").contains("return a + b"));
    assert_eq!(w.undo_all().undone, vec![1]);
    assert_eq!(w.read("src/app.py"), before);
}

#[test]
fn edit_file_says_what_to_do_when_the_block_is_not_unique_or_not_found() {
    let w = ws();
    let e = w
        .run(
            "edit_file",
            json!({ "path": "src/app.py", "old_text": "return", "new_text": "yield" }),
        )
        .unwrap_err();
    assert!(
        e.contains("matches 2 places") && e.contains("lines 2, 6"),
        "{e}"
    );
    assert!(e.contains("replace_all"), "{e}");
    let e = w
        .run(
            "edit_file",
            json!({ "path": "src/app.py", "old_text": "def add(a, b):\n    return a * b", "new_text": "x" }),
        )
        .unwrap_err();
    assert!(e.contains("not found") && e.contains("read_file"), "{e}");
    assert!(e.contains("line 1"), "{e}");
    // replace_all changes each one.
    let out = w
        .run(
            "edit_file",
            json!({ "path": "src/app.py", "old_text": "add(", "new_text": "plus(", "replace_all": true }),
        )
        .unwrap();
    assert!(out.contains("replaced 2 places"), "{out}");
    assert!(!w.read("src/app.py").contains("add("));
    // Nothing was recorded for the refusals.
    assert_eq!(w.store.task(TASK).unwrap().unwrap().steps.len(), 1);
}

#[test]
fn edit_file_falls_back_to_ignoring_spaces_and_keeps_the_indentation() {
    let w = ws();
    let out = w
        .run(
            "edit_file",
            json!({
                "path": "src/app.py",
                "old_text": "def add(a, b):\n  return a - b\n",
                "new_text": "def add(a, b):\n  # sum\n  return a + b\n",
            }),
        )
        .unwrap();
    assert!(out.contains("ignoring spaces"), "{out}");
    assert_eq!(
        w.read("src/app.py"),
        "def add(a, b):\n    # sum\n    return a + b\n\n\ndef twice(x):\n    return add(x, x)\n"
    );
}

#[test]
fn edit_file_keeps_windows_line_ends() {
    let w = ws();
    fs::write(w.proj.join("crlf.txt"), "a\r\nb\r\nc\r\n").unwrap();
    w.run(
        "edit_file",
        json!({ "path": "crlf.txt", "old_text": "b\nc", "new_text": "B\nC\r\nD" }),
    )
    .unwrap();
    assert_eq!(w.read("crlf.txt"), "a\r\nB\r\nC\r\nD\r\n");
}

#[test]
fn edit_and_overwrite_use_the_existing_line_ending_style() {
    let w = ws();
    fs::write(w.proj.join("lf.txt"), "a\nb\n").unwrap();
    fs::write(w.proj.join("crlf.txt"), "\u{feff}a\r\nb\r\n").unwrap();
    w.run(
        "edit_file",
        json!({
            "path": "lf.txt", "old_text": "a\r\nb", "new_text": "A\r\nB",
        }),
    )
    .unwrap();
    assert_eq!(w.read("lf.txt"), "A\nB\n");
    w.run(
        "write_file",
        json!({ "path": "crlf.txt", "content": "x\r\ny\nz\n" }),
    )
    .unwrap();
    assert_eq!(w.read("crlf.txt"), "\u{feff}x\r\ny\r\nz\r\n");
    assert!(
        w.run(
            "write_file",
            json!({ "path": "crlf.txt", "content": "x\ny\nz\n" })
        )
        .unwrap_err()
        .starts_with("No change")
    );
}

#[test]
fn replace_all_checks_the_result_size_before_expanding_it() {
    let w = ws();
    let before = "a".repeat(CHANGE_MAX_BYTES as usize);
    fs::write(w.proj.join("large.txt"), &before).unwrap();
    let err = w
        .run(
            "edit_file",
            json!({
                "path": "large.txt", "old_text": "a", "new_text": "x".repeat(CONTENT_MAX_BYTES),
                "replace_all": true,
            }),
        )
        .unwrap_err();
    assert!(err.contains("would be too big"), "{err}");
    assert!(w.read("large.txt") == before);
    assert!(w.store.task(TASK).unwrap().is_none());
}

#[test]
fn replace_all_explains_why_ambiguous_whitespace_matches_are_refused() {
    let w = ws();
    fs::write(
        w.proj.join("spaces.txt"),
        "  one\n  two\n\n    one\n    two\n",
    )
    .unwrap();
    let err = w.run("edit_file", json!({
        "path": "spaces.txt", "old_text": "one\ntwo", "new_text": "three", "replace_all": true,
    })).unwrap_err();
    assert!(
        err.contains("spaces are ignored") && err.contains("replace_all needs exact matches"),
        "{err}"
    );
}

#[test]
fn undo_recovers_an_interrupted_write_but_refuses_unrelated_bytes() {
    let w = ws();
    let path = w.proj.join("src/app.py");
    let before = fs::read(&path).unwrap();
    let after = b"new file content\n";
    let mut step = new_step("write_file", StepKind::Modify, &path, &w.proj);
    step.before_hash = Some(hash(&before));
    step.after_hash = Some(hash(after));
    w.store
        .begin_write(CHAT, TASK, step, Some(&before), after)
        .unwrap();

    fs::write(&path, b"an unrelated edit").unwrap();
    assert!(!w.undo_all().refused.is_empty());
    assert_eq!(fs::read(&path).unwrap(), b"an unrelated edit");

    fs::write(&path, &after[..8]).unwrap();
    assert_eq!(w.undo_all().undone, vec![1]);
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn undo_removes_an_interrupted_create() {
    let w = ws();
    let path = w.proj.join("new.txt");
    let after = b"new file content\n";
    let mut step = new_step("write_file", StepKind::Create, &path, &w.proj);
    step.after_hash = Some(hash(after));
    w.store.begin_write(CHAT, TASK, step, None, after).unwrap();
    fs::write(&path, &after[..8]).unwrap();
    assert_eq!(w.undo_all().undone, vec![1]);
    assert!(!path.exists());
}

#[test]
fn checked_remove_source_handles_a_concurrent_change_safely() {
    let w = ws();
    let path = w.proj.join("src/app.py");
    let place = Allowed {
        abs: path.clone(),
        root: w.proj.clone(),
    };
    let (parent, name) = parent_of(&path, &w.proj).unwrap();
    let source = checked_remove_source(&place).unwrap();
    let moved = path.with_file_name("moved.py");
    #[cfg(windows)]
    {
        assert!(fs::write(&path, "different content").is_err());
        assert!(fs::rename(&path, &moved).is_err());
        fsops::remove_checked(&parent, &name, source).unwrap();
        assert!(!path.exists());
    }
    #[cfg(target_os = "linux")]
    {
        fs::rename(&path, &moved).unwrap();
        fs::write(&path, "different content").unwrap();
        assert!(fsops::remove_checked(&parent, &name, source).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "different content");
    }
}

#[test]
fn write_file_over_an_existing_file_is_an_overwrite_with_a_diff() {
    let w = ws();
    let p = plan(
        &w.folders(),
        "write_file",
        &json!({ "path": "src/app.py", "content": "print(1)\n" }),
    )
    .unwrap();
    assert!(p.overwrite);
    assert_eq!(p.kind, "modify");
    assert_eq!(p.diff.added, 1);
    assert!(p.diff.removed >= 5);
    let same = plan(
        &w.folders(),
        "write_file",
        &json!({ "path": "src/app.py", "content": w.read("src/app.py") }),
    );
    assert!(same.unwrap_err().starts_with("No change"));
}

#[test]
fn delete_keeps_a_checkpoint_and_undo_brings_the_file_back() {
    let w = ws();
    let before = w.read("src/app.py");
    w.run("delete", json!({ "path": "src/app.py" })).unwrap();
    assert!(!w.proj.join("src/app.py").exists());
    assert_eq!(w.undo_all().undone, vec![1]);
    assert_eq!(w.read("src/app.py"), before);
    // A folder with something in it is never deleted.
    let e = w.run("delete", json!({ "path": "src" })).unwrap_err();
    assert!(e.contains("not empty"), "{e}");
    fs::create_dir(w.proj.join("empty")).unwrap();
    w.run("delete", json!({ "path": "empty" })).unwrap();
    assert!(!w.proj.join("empty").exists());
}

#[test]
fn move_never_replaces_and_undo_moves_back() {
    let w = ws();
    fs::write(w.proj.join("b.txt"), "b\n").unwrap();
    let e = w
        .run("move", json!({ "from": "src/app.py", "to": "b.txt" }))
        .unwrap_err();
    assert!(e.contains("already exists"), "{e}");
    w.run("move", json!({ "from": "src/app.py", "to": "main.py" }))
        .unwrap();
    assert!(w.proj.join("main.py").exists() && !w.proj.join("src/app.py").exists());
    w.run("move", json!({ "from": "src", "to": "lib" }))
        .unwrap();
    assert!(w.proj.join("lib").is_dir());
    let e = w
        .run("move", json!({ "from": "lib", "to": "lib/inner" }))
        .unwrap_err();
    assert!(e.contains("into itself"), "{e}");
    assert_eq!(w.undo_all().undone, vec![2, 1]);
    assert!(w.proj.join("src/app.py").exists() && !w.proj.join("lib").exists());
}

#[test]
fn h4_folder_move_checks_descendants_and_auto_file_count() {
    use crate::permissions::engine::{Verdict, planned_change_verdict};
    use crate::permissions::mode::Mode;
    use crate::permissions::model::{Capability, Decision, ProfileId};

    let w = ws();
    let args = json!({"from": "src", "to": "lib"});
    let original = plan(&w.folders(), "move", &args).unwrap();
    fs::create_dir(w.proj.join("src/.git")).unwrap();
    assert!(
        plan(&w.folders(), "move", &args)
            .unwrap_err()
            .contains(".git")
    );
    assert!(apply(&original, &w.folders(), &w.ctx()).steps.is_empty());
    assert!(!w.proj.join("lib").exists());
    fs::remove_dir(w.proj.join("src/.git")).unwrap();

    let link = w.proj.join("src/other.py");
    fs::hard_link(w.outside.join("keep.txt"), &link).unwrap();
    assert!(
        plan(&w.folders(), "move", &args)
            .unwrap_err()
            .contains("hard link")
    );
    fs::remove_file(link).unwrap();

    for i in 0..20 {
        fs::write(w.proj.join(format!("src/file{i}")), "").unwrap();
    }
    let broad = plan(&w.folders(), "move", &args).unwrap();
    assert!(broad.broad_move());
    assert!(apply(&original, &w.folders(), &w.ctx()).steps.is_empty());
    let verdict = Verdict {
        decision: Decision::Allow,
        rule: "modeEdit",
        reason: String::new(),
        capability: Some(Capability::Write),
        profile: ProfileId::Coding,
        scope: w.folders(),
    };
    assert_eq!(
        planned_change_verdict(verdict.clone(), Mode::Auto, broad.broad_move()).decision,
        Decision::Ask
    );
    assert_eq!(
        planned_change_verdict(verdict, Mode::AcceptEdits, broad.broad_move()).decision,
        Decision::Allow
    );
}

#[test]
fn h4_folder_move_with_uncertain_file_count_asks_and_still_checks_descendants() {
    let w = ws();
    let args = json!({"from": "src", "to": "lib"});
    for i in 0..MOVE_COUNT_ENTRIES {
        fs::create_dir(w.proj.join(format!("src/dir{i}"))).unwrap();
    }
    let broad = plan(&w.folders(), "move", &args).unwrap();
    assert!(broad.broad_move());
    fs::create_dir(w.proj.join("src/dir0/.git")).unwrap();
    assert!(apply(&broad, &w.folders(), &w.ctx()).steps.is_empty());
    assert!(!w.proj.join("lib").exists());
}

#[test]
fn create_folder_and_its_undo() {
    let w = ws();
    w.run("create_folder", json!({ "path": "a/b" })).unwrap();
    assert!(w.proj.join("a/b").is_dir());
    let e = w.run("create_folder", json!({ "path": "a" })).unwrap_err();
    assert!(e.contains("already exists"), "{e}");
    w.undo_all();
    assert!(!w.proj.join("a").exists());
}

#[test]
fn nothing_outside_the_folders_or_secret_or_odd_is_ever_changed() {
    let w = ws();
    let outside = w.outside.join("new.txt").display().to_string();
    for (tool, args) in [
        ("write_file", json!({ "path": outside, "content": "x" })),
        (
            "write_file",
            json!({ "path": "../outside/new.txt", "content": "x" }),
        ),
        ("write_file", json!({ "path": ".env", "content": "KEY=1" })),
        ("write_file", json!({ "path": "id_rsa", "content": "k" })),
        (
            "write_file",
            json!({ "path": "secrets/a.txt", "content": "k" }),
        ),
        (
            "write_file",
            json!({ "path": "server.pem", "content": "k" }),
        ),
        ("create_folder", json!({ "path": ".ssh" })),
        ("delete", json!({ "path": "." })),
        ("delete", json!({ "path": w.proj.display().to_string() })),
        (
            "move",
            json!({ "from": "src/app.py", "to": w.outside.join("app.py").display().to_string() }),
        ),
        (
            "write_file",
            json!({ "path": "\\\\server\\share\\x.txt", "content": "x" }),
        ),
    ] {
        let r = plan(&w.folders(), tool, &args);
        assert!(r.is_err(), "{tool} {args} was planned");
    }
    if cfg!(windows) {
        for p in [
            "CON",
            "nul.txt",
            "a.txt:stream",
            "trail.",
            "PROGRA~1\\x.txt",
        ] {
            let r = plan(
                &w.folders(),
                "write_file",
                &json!({ "path": p, "content": "x" }),
            );
            assert!(r.is_err(), "{p} was planned");
        }
    }
    assert!(!w.outside.join("new.txt").exists());
    assert!(w.store.task(TASK).unwrap().is_none());
}

#[test]
fn a_link_on_the_way_is_refused_even_when_swapped_in_after_planning() {
    let w = ws();
    // A junction (Windows) or symlink (Linux) inside the project, pointing outside.
    if junction_or_skip(&w.proj.join("out"), &w.outside, "edits: link to outside") {
        let e = plan(
            &w.folders(),
            "write_file",
            &json!({ "path": "out/evil.txt", "content": "x" }),
        )
        .unwrap_err();
        assert!(e.contains("link"), "{e}");
        let e = plan(
            &w.folders(),
            "edit_file",
            &json!({ "path": "out/keep.txt", "old_text": "outside", "new_text": "x" }),
        )
        .unwrap_err();
        assert!(e.contains("link"), "{e}");
    }
    // Planned inside a real folder, which is then swapped for a link before applying.
    fs::create_dir(w.proj.join("sub")).unwrap();
    let p = plan(
        &w.folders(),
        "write_file",
        &json!({ "path": "sub/x.txt", "content": "x" }),
    )
    .unwrap();
    fs::remove_dir(w.proj.join("sub")).unwrap();
    if junction_or_skip(&w.proj.join("sub"), &w.outside, "edits: swapped link") {
        let done = apply(&p, &w.folders(), &w.ctx());
        assert!(done.error.is_some());
        assert!(done.steps.is_empty());
        assert!(!w.outside.join("x.txt").exists());
    }
}

#[test]
fn a_file_changed_after_planning_is_not_touched() {
    let w = ws();
    let p = plan(
        &w.folders(),
        "edit_file",
        &json!({ "path": "src/app.py", "old_text": "a - b", "new_text": "a + b" }),
    )
    .unwrap();
    fs::write(w.proj.join("src/app.py"), "the user's own work\n").unwrap();
    let done = apply(&p, &w.folders(), &w.ctx());
    assert!(done.error.unwrap().contains("changed after"));
    assert_eq!(w.read("src/app.py"), "the user's own work\n");
    assert!(w.store.task(TASK).unwrap().is_none());
}

#[test]
fn undo_refuses_and_says_why_when_the_file_changed_since() {
    let w = ws();
    w.run(
        "edit_file",
        json!({ "path": "src/app.py", "old_text": "a - b", "new_text": "a + b" }),
    )
    .unwrap();
    fs::write(w.proj.join("src/app.py"), "later work\n").unwrap();
    let r = w.undo_all();
    assert!(r.undone.is_empty());
    assert!(
        r.refused[0].1.contains("was changed after this step"),
        "{:?}",
        r
    );
    assert_eq!(w.read("src/app.py"), "later work\n");
    // Something new where a deleted file was: not overwritten either.
    fs::write(w.proj.join("gone.txt"), "x\n").unwrap();
    w.run("delete", json!({ "path": "gone.txt" })).unwrap();
    fs::write(w.proj.join("gone.txt"), "new\n").unwrap();
    let r = undo(&w.store, &w.folders(), CHAT, TASK, Some(2)).unwrap();
    assert!(r.refused[0].1.contains("not overwritten"), "{:?}", r);
    assert_eq!(w.read("gone.txt"), "new\n");
}

#[test]
fn undoing_the_whole_task_follows_its_steps_backwards() {
    let w = ws();
    w.run("write_file", json!({ "path": "n.txt", "content": "1\n" }))
        .unwrap();
    w.run(
        "edit_file",
        json!({ "path": "n.txt", "old_text": "1", "new_text": "2" }),
    )
    .unwrap();
    w.run("move", json!({ "from": "n.txt", "to": "m.txt" }))
        .unwrap();
    // A single earlier step can't be undone while a later one changed the same file.
    let r = undo(&w.store, &w.folders(), CHAT, TASK, Some(1)).unwrap();
    assert!(!r.refused.is_empty());
    let r = w.undo_all();
    assert_eq!(r.undone, vec![3, 2, 1]);
    assert!(!w.proj.join("n.txt").exists() && !w.proj.join("m.txt").exists());
    // Done twice: nothing left.
    assert!(undo(&w.store, &w.folders(), CHAT, TASK, None).is_err());
}

#[test]
fn undo_only_works_inside_the_workspace_and_for_its_own_chat() {
    let w = ws();
    w.run("write_file", json!({ "path": "n.txt", "content": "1\n" }))
        .unwrap();
    let r = undo(&w.store, &[], CHAT, TASK, None).unwrap();
    assert!(r.undone.is_empty() && !r.refused.is_empty());
    assert!(w.proj.join("n.txt").exists());
    assert!(
        undo(
            &w.store,
            &w.folders(),
            "bbbbbbbbbbbbbbbbbbbbbbbb",
            TASK,
            None
        )
        .is_err()
    );
}

#[test]
fn stored_args_cut_long_text() {
    let long = "x".repeat(5000);
    let v = stored_args(&json!({ "path": "a", "content": long }));
    assert!(v["content"].as_str().unwrap().len() < 2100);
    assert_eq!(v["path"], "a");
}

/// Every change in `dev/` goes through `fsops.rs` (checked handles); the write tools never
/// open, write, rename or remove anything by path themselves.
#[test]
fn edits_change_the_disk_only_through_fsops() {
    let source = include_str!("edits.rs");
    for f in [
        "fs::write(",
        "fs::remove_file(",
        "fs::remove_dir(",
        "fs::rename(",
        "fs::create_dir(",
        "fs::copy(",
        "File::create(",
        "File::open(",
        "OpenOptions",
        "fs::read(",
    ] {
        assert!(!source.contains(f), "dev/edits.rs uses {f}");
    }
}

#[test]
fn only_a_replacement_of_most_of_a_long_enough_file_counts_as_whole() {
    let w = ws();
    let whole = |tool: &str, args: Value| plan(&w.folders(), tool, &args).unwrap().whole_file;
    // A 6-line file is too small for a smaller edit to matter, whatever the old span.
    let small = w.read("src/app.py");
    assert!(!whole(
        "write_file",
        json!({"path": "src/app.py", "content": "x = 1\n"})
    ));
    assert!(!whole(
        "edit_file",
        json!({"path": "src/app.py", "old_text": small.trim_end(), "new_text": "x = 1"})
    ));
    fs::write(w.proj.join("one.js"), "const owls = 42;\n").unwrap();
    assert!(!whole(
        "edit_file",
        json!({"path": "one.js", "old_text": "42", "new_text": "43"})
    ));
    // A long file: a one-line edit is small, a replacement of most lines or a rewrite is whole.
    let long = (1..=20).map(|n| format!("line {n}\n")).collect::<String>();
    fs::write(w.proj.join("long.txt"), &long).unwrap();
    assert!(!whole(
        "edit_file",
        json!({"path": "long.txt", "old_text": "line 3", "new_text": "line three"})
    ));
    let most = (1..=17).map(|n| format!("line {n}\n")).collect::<String>();
    assert!(whole(
        "edit_file",
        json!({"path": "long.txt", "old_text": most, "new_text": "x\n"})
    ));
    assert!(whole(
        "write_file",
        json!({"path": "long.txt", "content": "new\n"})
    ));
    // A new file is not a rewrite of anything.
    assert!(!whole(
        "write_file",
        json!({"path": "fresh.txt", "content": "new\n"})
    ));
}

/// S15: what "the same path, or a folder around or inside it" means for Undo across branches.
#[test]
fn paths_overlap_compares_whole_folder_names() {
    use super::paths_overlap;
    let both = |a: &str, b: &str| {
        assert_eq!(paths_overlap(a, b), paths_overlap(b, a), "{a} / {b}");
        paths_overlap(a, b)
    };
    assert!(both("/work/src/a.txt", "/work/src/a.txt"));
    // A folder and what is in it, however deep; a trailing separator changes nothing.
    assert!(both("/work/src", "/work/src/a.txt"));
    assert!(both("/work", "/work/src/deep/er/a.txt"));
    assert!(both("/work/src/", "/work/src/a.txt"));
    // Beside each other: a name that only starts the same is another folder.
    assert!(!both("/work/src", "/work/src2"));
    assert!(!both("/work/src/a.txt", "/work/src2/a.txt"));
    assert!(!both("/work/src/a.txt", "/work/src/a.txt.bak"));
    assert!(!both("/work/src/a.txt", "/work/src/b.txt"));
    // Several workspace folders holding the same names.
    assert!(!both("/one/src/a.txt", "/two/src/a.txt"));
    if cfg!(windows) {
        assert!(both("C:\\Work\\SRC\\A.txt", "c:/work/src/a.TXT"));
        assert!(both("C:\\Work\\Src", "c:\\work\\src\\a.txt"));
        assert!(!both("C:\\Work\\Src", "c:\\work\\src2\\a.txt"));
        assert!(!both("C:\\work\\a.txt", "D:\\work\\a.txt"));
    } else {
        assert!(!both("/work/SRC/a.txt", "/work/src/a.txt"));
    }
}
