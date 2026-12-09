//! The start-up fault matrix (review 07 G6 / R-G6), each row on a temporary folder: the app
//! either starts with a notice or shows an error page; it never panics, never exits silently
//! and never deletes anything.

use super::*;
use crate::test_support::TempDir;

/// A data folder inside a fresh temporary folder, plus a separate fallback log folder.
struct Case {
    root: TempDir,
    fallback: TempDir,
}

impl Case {
    fn new() -> Self {
        let root = TempDir::new();
        fs::create_dir_all(&root.0).unwrap();
        Self {
            root,
            fallback: TempDir::new(),
        }
    }

    fn data(&self) -> PathBuf {
        self.root.0.join("data")
    }

    fn paths(&self) -> AppPaths {
        AppPaths::under(self.data())
    }

    /// The fake Ollama is never contacted at start-up; any loopback address will do.
    fn start(&self) -> Started {
        let client = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
        start(
            Ok(self.data()),
            &client,
            None,
            &self.fallback.0,
            no_picker(),
            Arc::new(crate::permissions::confirm::NoDialog),
        )
        .expect("a log somewhere")
    }

    fn fallback_log(&self) -> String {
        fs::read_to_string(self.fallback.0.join("logs").join("observatory.log")).unwrap_or_default()
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root.0);
        let _ = fs::remove_dir_all(&self.fallback.0);
    }
}

fn kinds(faults: &[Fault]) -> Vec<&str> {
    faults.iter().map(|f| f.kind).collect()
}

#[test]
fn a_fresh_folder_starts_cleanly_with_every_service_and_the_lock() {
    let case = Case::new();
    let started = case.start();
    assert!(started.status.fatal.is_none(), "{:?}", started.status.fatal);
    assert!(
        started.status.warnings.is_empty(),
        "{:?}",
        started.status.warnings
    );
    assert!(started.services.is_some());
    let lock = started.lock.as_ref().expect("the data lock");
    assert_eq!(lock.path(), case.paths().lock_file);
    assert_eq!(started.logger.dir(), case.paths().logs);
    assert_eq!(
        started.status.log_dir.as_deref(),
        Some(case.paths().logs.display().to_string().as_str())
    );
    // The chats folder and the starter skills exist; nothing went to the fallback log.
    assert!(case.paths().chats.is_dir());
    assert!(case.paths().skills.is_dir());
    assert!(!case.fallback.0.exists());
}

#[test]
fn the_data_folder_being_a_file_is_fatal_touches_nothing_and_logs_to_the_fallback() {
    let case = Case::new();
    fs::write(case.data(), "not a folder").unwrap();
    let started = case.start();
    let fatal = started.status.fatal.as_ref().expect("fatal");
    assert_eq!(fatal.kind, "data_folder");
    assert_eq!(fatal.title, "Observatory’s data folder is a file");
    assert_eq!(
        fatal.path.as_deref(),
        Some(case.data().display().to_string().as_str())
    );
    assert!(fatal.detail.contains("Nothing was deleted or changed."));
    assert!(started.services.is_none() && started.lock.is_none());
    assert_eq!(fs::read_to_string(case.data()).unwrap(), "not a folder");
    assert_eq!(started.logger.dir(), case.fallback.0.join("logs"));
}

#[test]
fn a_data_folder_that_cannot_be_created_is_fatal() {
    let case = Case::new();
    // The parent of the data folder is a file, so the folder can't be made.
    let blocker = case.root.0.join("blocker");
    fs::write(&blocker, "x").unwrap();
    let client = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
    let started = start(
        Ok(blocker.join("data")),
        &client,
        None,
        &case.fallback.0,
        no_picker(),
        Arc::new(crate::permissions::confirm::NoDialog),
    )
    .unwrap();
    let fatal = started.status.fatal.expect("fatal");
    assert_eq!(fatal.kind, "data_folder");
    assert_eq!(fatal.title, "Observatory can’t create its data folder");
    assert!(started.services.is_none());
}

#[test]
fn no_data_folder_from_windows_is_fatal() {
    let case = Case::new();
    let client = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
    let started = start(
        Err("no profile".into()),
        &client,
        None,
        &case.fallback.0,
        no_picker(),
        Arc::new(crate::permissions::confirm::NoDialog),
    )
    .unwrap();
    let fatal = started.status.fatal.expect("fatal");
    assert_eq!(fatal.title, "Observatory can’t find its data folder");
    assert!(fatal.detail.contains("no profile"));
}

#[test]
fn chats_being_a_file_is_fatal_and_the_file_is_kept() {
    let case = Case::new();
    fs::create_dir_all(case.data()).unwrap();
    fs::write(case.paths().chats, "mine").unwrap();
    let started = case.start();
    let fatal = started.status.fatal.as_ref().expect("fatal");
    assert_eq!(fatal.kind, "chats");
    assert_eq!(fatal.title, "The chats folder is a file");
    assert!(started.services.is_none());
    assert_eq!(fs::read_to_string(case.paths().chats).unwrap(), "mine");
    // The data folder itself is fine, so the log is in its usual place and says why.
    let log = fs::read_to_string(case.paths().logs.join("observatory.log")).unwrap_or_default();
    assert!(
        log.is_empty(),
        "start() itself logs nothing; main.rs logs the fault"
    );
}

#[test]
fn logs_being_a_file_moves_the_log_to_the_fallback_with_a_warning() {
    let case = Case::new();
    fs::create_dir_all(case.data()).unwrap();
    fs::write(case.paths().logs, "mine").unwrap();
    let started = case.start();
    assert!(started.status.fatal.is_none(), "{:?}", started.status.fatal);
    assert!(started.services.is_some(), "the app still runs");
    assert_eq!(kinds(&started.status.warnings), ["log"]);
    let warning = &started.status.warnings[0];
    assert_eq!(warning.title, "The log folder can’t be used");
    assert!(
        warning.detail.contains("a file is in the way"),
        "{}",
        warning.detail
    );
    assert_eq!(started.logger.dir(), case.fallback.0.join("logs"));
    started.logger.info("app", "still logging", &[]);
    assert!(case.fallback_log().contains("still logging"));
    assert_eq!(fs::read_to_string(case.paths().logs).unwrap(), "mine");
}

#[test]
fn uploads_skills_or_exports_being_files_are_warnings() {
    let case = Case::new();
    fs::create_dir_all(case.data()).unwrap();
    let p = case.paths();
    for f in [&p.uploads, &p.skills, &p.exports] {
        fs::write(f, "mine").unwrap();
    }
    let started = case.start();
    assert!(started.status.fatal.is_none(), "{:?}", started.status.fatal);
    assert!(started.services.is_some());
    assert_eq!(
        kinds(&started.status.warnings),
        ["folder", "folder", "folder"]
    );
    let titles: Vec<&str> = started
        .status
        .warnings
        .iter()
        .map(|f| f.title.as_str())
        .collect();
    assert_eq!(
        titles,
        [
            "The attached files folder is a file",
            "The skills folder is a file",
            "The exports folder is a file"
        ]
    );
    for f in [&p.uploads, &p.skills, &p.exports] {
        assert_eq!(fs::read_to_string(f).unwrap(), "mine");
    }
}

#[test]
fn garbage_settings_are_a_warning_and_the_file_is_untouched() {
    for (name, bytes) in [
        ("garbage", b"{not json".as_slice()),
        ("empty", b"".as_slice()),
        ("array", b"[1,2]".as_slice()),
        ("null", b"null".as_slice()),
    ] {
        let case = Case::new();
        fs::create_dir_all(case.data()).unwrap();
        fs::write(case.paths().settings, bytes).unwrap();
        let started = case.start();
        assert!(started.status.fatal.is_none(), "{name}");
        assert!(started.services.is_some(), "{name}");
        assert_eq!(kinds(&started.status.warnings), ["settings"], "{name}");
        assert_eq!(
            started.status.warnings[0].title,
            "Your settings file can’t be read"
        );
        assert_eq!(fs::read(case.paths().settings).unwrap(), bytes, "{name}");
    }
}

#[test]
fn settings_with_a_byte_order_mark_are_fine() {
    let case = Case::new();
    fs::create_dir_all(case.data()).unwrap();
    fs::write(case.paths().settings, b"\xEF\xBB\xBF{\"theme\": \"dark\"}").unwrap();
    assert_eq!(check_settings(&case.paths().settings), None);
}

#[test]
fn settings_being_a_folder_is_a_warning() {
    let case = Case::new();
    fs::create_dir_all(case.paths().settings).unwrap();
    let started = case.start();
    assert!(started.status.fatal.is_none());
    assert_eq!(kinds(&started.status.warnings), ["settings"]);
    assert!(
        started.status.warnings[0]
            .detail
            .contains("A folder has the settings file’s name")
    );
}

#[test]
fn a_data_folder_in_use_by_another_process_is_fatal_and_untouched() {
    let case = Case::new();
    fs::create_dir_all(case.data()).unwrap();
    let other = DataLock::acquire(&case.paths().lock_file).unwrap();
    let started = case.start();
    let fatal = started.status.fatal.as_ref().expect("fatal");
    assert_eq!(fatal.kind, "in_use");
    assert_eq!(fatal.title, "Observatory is already using this data folder");
    assert!(started.services.is_none() && started.lock.is_none());
    // Nothing was created in the data folder: no log, no chats, no skills.
    let names: Vec<String> = fs::read_dir(case.data())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, [crate::paths::LOCK_FILE]);
    assert_eq!(started.logger.dir(), case.fallback.0.join("logs"));
    drop(other);
}

#[test]
fn a_second_start_on_the_same_folder_is_refused_while_the_first_runs() {
    let case = Case::new();
    let first = case.start();
    assert!(first.status.fatal.is_none());
    let second = case.start();
    assert_eq!(second.status.fatal.map(|f| f.kind), Some("in_use"));
    drop(first);
    let third = case.start();
    assert!(
        third.status.fatal.is_none(),
        "free again once the first has gone"
    );
}

#[test]
fn every_fault_has_a_log_line_with_its_kind_and_path() {
    let f =
        Fault::new("chats", "The chats folder is a file", "Move it.").at(Path::new(r"C:\d\chats"));
    assert_eq!(
        f.log_line(),
        r"startup fault [chats]: The chats folder is a file (C:\d\chats): Move it."
    );
}

#[test]
fn s8a_first_run_means_no_settings_file_and_no_chats() {
    // A brand-new folder: first run.
    let case = Case::new();
    assert!(case.start().status.first_run);

    // A settings file (even one only saying `setup: "skip"`): not a first run.
    let case = Case::new();
    fs::create_dir_all(case.data()).unwrap();
    fs::write(case.paths().settings, r#"{"setup": "skip"}"#).unwrap();
    assert!(!case.start().status.first_run);

    // Chats but no settings (an older copy or a restore): not a first run.
    let case = Case::new();
    fs::create_dir_all(case.paths().chats).unwrap();
    fs::write(case.paths().chats.join("abc.json"), "{}").unwrap();
    assert!(!case.start().status.first_run);

    // Other files in the chats folder don't count.
    let case = Case::new();
    fs::create_dir_all(case.paths().chats).unwrap();
    fs::write(case.paths().chats.join("notes.txt"), "x").unwrap();
    assert!(case.start().status.first_run);

    // A fatal start is never a first run.
    let case = Case::new();
    fs::write(case.data(), "not a folder").unwrap();
    assert!(!case.start().status.first_run);
}

/// The self-tests and these tests never open a folder dialog.
fn no_picker() -> std::sync::Arc<dyn crate::data::picker::FolderPicker> {
    std::sync::Arc::new(crate::data::picker::NoPicker)
}
