use super::redact::{self, Redactor};
use super::*;
use crate::test_support::TempDir;
use std::time::Duration;

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

/// A fake owner: none of these folders exist, and the real environment is never used.
fn fake_roots() -> Redactor {
    Redactor::with_roots([
        (PathBuf::from(r"C:\Users\Alex Smith"), "%USERPROFILE%"),
        (
            PathBuf::from(r"C:\Users\Alex Smith\AppData\Roaming"),
            "%APPDATA%",
        ),
        (
            PathBuf::from(r"C:\Users\Alex Smith\AppData\Local"),
            "%LOCALAPPDATA%",
        ),
        (
            PathBuf::from(r"C:\Users\Alex Smith\AppData\Local\Temp"),
            "%TEMP%",
        ),
    ])
}

fn open(dir: &TempDir, verbose: bool) -> Arc<Logger> {
    Logger::open_with(&dir.0, MAX_BYTES, fake_roots(), verbose).unwrap()
}

#[test]
fn each_line_has_a_timestamp_level_area_event_and_fields() {
    let dir = TempDir::new();
    let log = open(&dir, false);
    log.info(
        "app",
        "startup",
        &[("version", "1.2.3".into()), ("mode", "normal".into())],
    );
    log.error("command", "failed", &[("detail", text("it broke badly"))]);
    let text = read(&log.file(0));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2);
    let (stamp, rest) = lines[0].split_once(' ').unwrap();
    assert!(stamp.ends_with('Z') && stamp.contains('T'), "{stamp}");
    assert_eq!(rest, "INFO app startup: version=1.2.3 mode=normal");
    assert!(
        lines[1].ends_with(" ERROR command failed: detail=\"it broke badly\""),
        "{}",
        lines[1]
    );
    assert_eq!(log.dir(), dir.0.join("logs"));
}

#[test]
fn a_value_cannot_fake_a_second_line_or_a_field_and_long_ones_are_cut() {
    let dir = TempDir::new();
    let log = open(&dir, false);
    log.info(
        "app",
        "note",
        &[("text", "one\nINFO two\r\nthree x=\"y\"".into())],
    );
    log.info("app", "note", &[("text", "x".repeat(5000).into())]);
    let text = read(&log.file(0));
    assert_eq!(text.lines().count(), 2);
    let first = text.lines().next().unwrap();
    assert!(
        first.ends_with("text=\"one INFO two  three x='y'\""),
        "{first}"
    );
    assert!(text.lines().nth(1).unwrap().chars().count() < 700);
}

#[test]
fn rotates_at_the_cap_and_keeps_two_older_files() {
    let dir = TempDir::new();
    let log = Logger::open_with(&dir.0, 400, fake_roots(), false).unwrap();
    for i in 0..40 {
        log.info(
            "app",
            "note",
            &[
                ("n", format!("{i:02}").into()),
                ("pad", "some padding text".into()),
            ],
        );
    }
    for n in 0..=KEEP {
        let len = fs::metadata(log.file(n)).unwrap().len();
        assert!(len <= 400, "file {n} is {len} bytes");
    }
    assert!(
        !log.file(KEEP + 1).exists(),
        "only two older files are kept"
    );
    let all = format!(
        "{}{}{}",
        read(&log.file(2)),
        read(&log.file(1)),
        read(&log.file(0))
    );
    assert!(all.contains("n=39"));
    assert!(!all.contains("n=00"), "the oldest lines are dropped");
    let numbers: Vec<u32> = all
        .lines()
        .filter_map(|l| l.split(" n=").nth(1)?.split(' ').next()?.parse().ok())
        .collect();
    assert!(numbers.windows(2).all(|w| w[0] + 1 == w[1]), "{numbers:?}");
}

#[test]
fn retention_deletes_extra_and_old_files_but_never_the_current_log() {
    let dir = TempDir::new();
    let logs = dir.0.join("logs");
    fs::create_dir_all(&logs).unwrap();
    for name in [
        "observatory.log",
        "observatory.1.log",
        "observatory.2.log",
        "observatory.3.log",
        "observatory.9.log",
        "notes.txt",
    ] {
        fs::write(logs.join(name), "x\n").unwrap();
    }
    // Opening removes files beyond KEEP.
    let log = open(&dir, false);
    for gone in ["observatory.3.log", "observatory.9.log"] {
        assert!(!logs.join(gone).exists(), "{gone} kept");
    }
    for kept in [
        "observatory.log",
        "observatory.1.log",
        "observatory.2.log",
        "notes.txt",
    ] {
        assert!(logs.join(kept).exists(), "{kept} deleted");
    }
    // A rotated file older than the retention limit goes; the current log never does.
    let old = SystemTime::now() - Duration::from_secs((RETENTION_DAYS + 1) * 24 * 3600);
    for name in ["observatory.log", "observatory.2.log"] {
        let f = fs::File::options()
            .write(true)
            .open(logs.join(name))
            .unwrap();
        f.set_modified(old).unwrap();
    }
    assert_eq!(log.prune(SystemTime::now()), 1);
    assert!(!logs.join("observatory.2.log").exists());
    assert!(
        logs.join("observatory.1.log").exists(),
        "a recent rotated file stays"
    );
    assert!(
        logs.join("observatory.log").exists(),
        "the current log stays"
    );
}

#[test]
fn owner_folders_become_aliases_longest_first_in_every_spelling() {
    let r = fake_roots();
    let cases = [
        (
            r"C:\Users\Alex Smith\AppData\Roaming\com.zead.observatory",
            r"%APPDATA%\com.zead.observatory",
        ),
        (r"c:/users/alex smith/appdata/local/temp/x", "%TEMP%/x"),
        (
            r"\\?\C:\Users\Alex Smith\AppData\Local\Programs",
            r"%LOCALAPPDATA%\Programs",
        ),
        (r"C:\USERS\ALEX SMITH\Documents", r"%USERPROFILE%\Documents"),
        (r"C:\Users\Alex Smith", "%USERPROFILE%"),
        // Not a prefix of a longer name.
        (r"C:\Users\Alex Smithers\x", r"C:\Users\Alex Smithers\x"),
    ];
    for (input, want) in cases {
        assert_eq!(r.alias_paths(input), want, "{input}");
    }
    // A drive alone is never treated as an owner folder.
    let drive = Redactor::with_roots([(PathBuf::from(r"C:\"), "%USERPROFILE%")]);
    assert_eq!(drive.alias_paths(r"C:\x"), r"C:\x");
}

#[test]
fn credentials_never_reach_the_log_in_any_mode() {
    for verbose in [false, true] {
        let dir = TempDir::new();
        let log = open(&dir, verbose);
        log.error(
            "command",
            "failed",
            &[
                (
                    "detail",
                    text("request failed: Authorization: Bearer sk-SECRET-1 (401)"),
                ),
                (
                    "other",
                    "token=SECRET-2 password: \"SECRET 3\" api_key=SECRET-4".into(),
                ),
                ("header", "bearer SECRET-5".into()),
            ],
        );
        log_command_error(
            &log,
            "chat_send",
            "Authorization=Basic SECRET-6, then failed",
        );
        let text = read(&log.file(0));
        for secret in [
            "SECRET-1", "SECRET-2", "SECRET 3", "SECRET-4", "SECRET-5", "SECRET-6",
        ] {
            assert!(
                !text.contains(secret),
                "{secret} leaked (verbose={verbose}):\n{text}"
            );
        }
        assert!(text.contains(redact::REDACTED));
        // Ordinary field names that merely contain "token" are untouched.
        log.info(
            "chat",
            "turn",
            &[
                ("prompt_tokens", 12u64.into()),
                ("tokens_per_sec", "3.5".into()),
            ],
        );
        assert!(read(&log.file(0)).contains("prompt_tokens=12 tokens_per_sec=3.5"));
    }
}

#[test]
fn command_errors_keep_the_command_and_a_code_but_not_paths_or_skill_names() {
    let dir = TempDir::new();
    let log = open(&dir, false);
    log_command_error(
        &log,
        "dev_browse",
        r"The folder C:\Users\Alex Smith\Projects\Secret Plan\src is not allowed: see /tax-helper.",
    );
    log_command_error(
        &log,
        "dev_attach",
        r"Could not read D:\clients\acme\ledger.xlsx (os error 5)",
    );
    log_command_error(
        &log,
        "usage_get",
        r"\\fileserver\share\private is a network folder",
    );
    let text = read(&log.file(0));
    for private in [
        "Alex Smith",
        "Projects",
        "Secret Plan",
        "tax-helper",
        "clients",
        "acme",
        "ledger",
        "fileserver",
    ] {
        assert!(!text.contains(private), "{private} leaked:\n{text}");
    }
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines[0].contains("ERROR command failed: command=dev_browse code="),
        "{}",
        lines[0]
    );
    assert!(
        lines[0].contains(r"The folder %USERPROFILE%\… is not allowed: see /<skill>."),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].contains("Could not read <path> (os error 5)"),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].contains("<path> is a network folder"),
        "{}",
        lines[2]
    );
    // The same failure gets the same code, whatever its numbers.
    assert_eq!(
        redact::error_code("x", "failed after 3 tries"),
        redact::error_code("x", "failed after 40 tries")
    );
    assert_ne!(redact::error_code("x", "a"), redact::error_code("y", "a"));
}

#[test]
fn verbose_logging_keeps_aliased_paths_and_names_but_still_no_credentials() {
    let dir = TempDir::new();
    let log = open(&dir, true);
    log_command_error(
        &log,
        "dev_browse",
        r"C:\Users\Alex Smith\Projects\x is refused by /helper token=abc",
    );
    let text = read(&log.file(0));
    assert!(text.contains(r"%USERPROFILE%\Projects\x"), "{text}");
    assert!(text.contains("/helper"), "{text}");
    assert!(
        !text.contains("Alex Smith") && !text.contains("abc"),
        "{text}"
    );
}

#[test]
fn path_fields_are_aliased_or_hidden() {
    let dir = TempDir::new();
    let log = open(&dir, false);
    startup(
        &log,
        Some(Path::new(
            r"C:\Users\Alex Smith\AppData\Roaming\com.zead.observatory",
        )),
        "normal",
    );
    log.info(
        "import",
        "from LOCAL run",
        &[("source", path(Path::new(r"C:\Apps\LOCAL\data")))],
    );
    let text = read(&log.file(0));
    assert!(text.contains(r"INFO app startup: version="), "{text}");
    assert!(
        text.contains(r"mode=normal data_dir=%APPDATA%\com.zead.observatory verbose=false"),
        "{text}"
    );
    assert!(text.contains("source=<path>"), "{text}");
    assert!(!text.contains("Apps\\LOCAL"), "{text}");
}

#[test]
fn page_errors_keep_only_type_and_location_and_are_limited_per_minute() {
    let dir = TempDir::new();
    let log = open(&dir, false);
    let written = (0..30)
        .filter(|i| log.ui_error(&format!("boom {i}")))
        .count();
    assert_eq!(written, UI_ERRORS_PER_MINUTE as usize);
    assert_eq!(read(&log.file(0)).lines().count(), written);

    let dir2 = TempDir::new();
    let log2 = open(&dir2, false);
    let stack = "TypeError: Cannot read properties of undefined (reading 'my-secret-prompt')\n    at render (http://tauri.localhost/js/chat/stream.js:104:12)\n    at x (http://tauri.localhost/js/chat/view.js:9:1)";
    assert!(log2.ui_error(stack));
    assert!(
        log2.ui_error("Unhandled rejection: Error: C:\\Users\\Alex Smith\\x (js/chat/api.js:7:3)")
    );
    assert!(log2.ui_error(&"y".repeat(10_000)));
    let text = read(&log2.file(0));
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines[0].ends_with("WARN ui page error: type=TypeError at=chat/stream.js:104"),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].ends_with("WARN ui page error: type=rejection/Error at=chat/api.js:7"),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].ends_with("WARN ui page error: type=unknown at=-"),
        "{}",
        lines[2]
    );
    assert!(
        !text.contains("my-secret-prompt") && !text.contains("Alex Smith") && !text.contains("yyy"),
        "{text}"
    );
}

#[test]
fn the_diagnostics_export_is_redacted_again_and_never_overwrites() {
    let dir = TempDir::new();
    let log = open(&dir, false);
    log.info(
        "chat",
        "turn",
        &[("chat", "abc".into()), ("model", "qwen3:8b".into())],
    );
    // Lines an older version wrote, unredacted, must be cleaned on the way out too.
    let legacy = "2026-12-01T10:00:00.000Z ERROR command dev_browse failed: C:\\Users\\Alex Smith\\Projects\\Secret Plan is not allowed /tax-helper Authorization: Bearer sk-LEGACY\n";
    fs::write(log.file(2), legacy).unwrap();
    let exports = dir.0.join("exports");
    let header = [
        ("version", "1.2.3".to_owned()),
        (
            "data_dir",
            log.redactor().path(
                Path::new(r"C:\Users\Alex Smith\AppData\Roaming\com.zead.observatory"),
                false,
            ),
        ),
    ];
    let first = log.export(&exports, &header).unwrap();
    let second = log.export(&exports, &header).unwrap();
    assert_ne!(first, second, "an export never overwrites another");
    assert!(first.starts_with(&exports));
    let name = first.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with("observatory-diagnostics-") && name.ends_with(".txt"),
        "{name}"
    );
    let text = read(&first);
    assert!(
        text.starts_with("Observatory diagnostics export\n"),
        "{text}"
    );
    assert!(text.contains("version=1.2.3"));
    assert!(
        text.contains(r"data_dir=%APPDATA%\com.zead.observatory"),
        "{text}"
    );
    assert!(
        text.contains("INFO chat turn: chat=abc model=qwen3:8b"),
        "{text}"
    );
    assert!(text.contains("---- observatory.2 ----"), "{text}");
    for private in ["Alex Smith", "Secret Plan", "tax-helper", "sk-LEGACY"] {
        assert!(!text.contains(private), "{private} leaked:\n{text}");
    }
}

#[test]
fn an_unwritable_log_never_fails_the_caller() {
    let dir = TempDir::new();
    let log = open(&dir, false);
    fs::remove_dir_all(log.dir()).unwrap();
    log.info("app", "note", &[("text", "nowhere to go".into())]);
}

#[test]
fn every_log_call_uses_a_fixed_area_and_event() {
    // The area and event are code, never data: no call site formats them.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut stack = vec![src];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if p.extension().is_none_or(|e| e != "rs") || p.ends_with("applog/tests.rs") {
                continue;
            }
            let text = read(&p);
            for bad in [
                ".info(&format!(",
                ".warn(&format!(",
                ".error(&format!(",
                "log.info(&line",
                "log.warn(&line",
            ] {
                assert!(
                    !text.contains(bad),
                    "{} still logs free text: {bad}",
                    p.display()
                );
            }
        }
    }
}

/// Review S2a: a panic's message can quote data (a string-slice panic quotes what it cut).
/// The log keeps where it happened and what kind of panic it was; the message only in verbose
/// mode, and then redacted like any error text.
#[test]
fn panics_keep_location_and_kind_but_not_their_text() {
    // The standard library quotes the character it cut (older versions quoted the whole text).
    let quoted = '\u{5bc6}'; // 密, three bytes
    let secret = format!("secret reply text {quoted} and more");
    let cut = secret.find(quoted).unwrap() + 1; // inside the character's bytes
    let payload =
        std::panic::catch_unwind(|| secret[..std::hint::black_box(cut)].len()).unwrap_err();
    let message = payload.downcast_ref::<String>().unwrap();
    assert!(message.contains(quoted), "{message}");

    let dir = TempDir::new();
    let log = open(&dir, false);
    let at = r"C:\Users\Alex Smith\.cargo\registry\src\x\lib.rs";
    log.error(
        "app",
        "panic",
        &panic_fields("worker", Some((at, 42)), payload.as_ref(), false),
    );
    log.error(
        "app",
        "panic",
        &panic_fields(
            "worker",
            Some((r"app\src-tauri\src\main.rs", 7)),
            payload.as_ref(),
            false,
        ),
    );
    let text = read(&log.file(0));
    assert!(text.contains("kind=string_slice"), "{text}");
    assert!(text.contains("line=42"), "{text}");
    assert!(
        text.contains(r"at=%USERPROFILE%\.cargo\registry\src\x\lib.rs"),
        "{text}"
    );
    assert!(
        text.contains(r"at=app\src-tauri\src\main.rs line=7"),
        "{text}"
    );
    assert!(
        text.contains(&format!("chars={}", message.chars().count())),
        "{text}"
    );
    assert!(text.contains("thread=worker"), "{text}");
    assert!(!text.contains(quoted), "{text}");
    assert!(!text.contains("secret"), "{text}");
    assert!(!text.contains("char boundary"), "{text}");
    assert!(!text.contains("Alex Smith"), "{text}");
    assert!(!text.contains("message="), "{text}");

    // Other kinds by their standard start, any other text as `message`, a non-text payload.
    let kind = |p: Box<dyn std::any::Any + Send>| -> String {
        let fields = panic_fields("t", None, p.as_ref(), false);
        match &fields.iter().find(|(k, _)| *k == "kind").unwrap().1 {
            Value::Plain(s) => s.clone(),
            _ => panic!("kind is a plain word"),
        }
    };
    let unwrap_none = std::panic::catch_unwind(|| std::hint::black_box(None::<u8>).unwrap());
    assert_eq!(kind(unwrap_none.unwrap_err()), "unwrap_none");
    let index = std::panic::catch_unwind(|| [1u8; 1][std::hint::black_box(3)]);
    assert_eq!(kind(index.unwrap_err()), "index_out_of_bounds");
    assert_eq!(
        kind(Box::new(String::from("custom words from data"))),
        "message"
    );
    assert_eq!(kind(Box::new(7u32)), "other_payload");

    // Verbose: the message is added, still redacted (credentials and the profile never appear).
    let dir = TempDir::new();
    let log = open(&dir, true);
    let p: Box<dyn std::any::Any + Send> = Box::new(String::from(
        r"failed with Authorization: Bearer abc123 at C:\Users\Alex Smith\x",
    ));
    log.error("app", "panic", &panic_fields("t", None, p.as_ref(), true));
    let text = read(&log.file(0));
    assert!(text.contains("message="), "{text}");
    assert!(!text.contains("abc123"), "{text}");
    assert!(!text.contains("Alex Smith"), "{text}");
}

/// Both panic hooks (the early one in `lifecycle` and the app's) go through `log_panic`; neither
/// reads the payload itself.
#[test]
fn every_panic_hook_uses_the_redacting_logger() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mod_rs = read(&src.join("applog").join("mod.rs"));
    let lifecycle = read(&src.join("lifecycle").join("mod.rs"));
    assert!(mod_rs.contains("log_panic(&logger, \"panic\", info);"));
    assert!(
        lifecycle.contains("applog::log_panic(&logger, \"panic before the log was open\", info);")
    );
    assert!(
        !lifecycle.contains("payload"),
        "the early hook reads no payload itself"
    );
}

/// S9: on Linux the home folder is aliased as `~` (Windows keeps `%USERPROFILE%` and friends).
#[cfg(not(windows))]
mod linux_paths {
    use super::*;

    fn home() -> Redactor {
        Redactor::with_roots([(PathBuf::from("/home/alex"), redact::HOME_ALIAS)])
    }

    #[test]
    fn the_home_folder_becomes_a_tilde() {
        let r = home();
        let cases = [
            (
                "/home/alex/.local/share/com.zead.observatory",
                "~/.local/share/com.zead.observatory",
            ),
            ("/home/alex", "~"),
            ("/home/alex/", "~/"),
            // Not a prefix of a longer name, and not a folder inside another path.
            ("/home/me/x", "/home/me/x"),
            ("/srv/home/alex/x", "/srv/home/alex/x"),
        ];
        for (input, want) in cases {
            assert_eq!(r.alias_paths(input), want, "{input}");
        }
        // The root folder and one-letter folders are never treated as an owner's folder.
        for root in ["/", "/h"] {
            let r = Redactor::with_roots([(PathBuf::from(root), redact::HOME_ALIAS)]);
            assert_eq!(r.alias_paths("/h/x"), "/h/x", "{root}");
        }
    }

    #[test]
    fn a_home_path_is_named_by_its_alias_and_other_paths_are_hidden() {
        let r = home();
        assert_eq!(
            r.path(
                Path::new("/home/alex/.local/share/com.zead.observatory"),
                false
            ),
            "~/.local/share/com.zead.observatory"
        );
        assert_eq!(r.path(Path::new("/opt/secret/project"), false), "<path>");
        assert_eq!(
            r.path(Path::new("/opt/secret/project"), true),
            "/opt/secret/project"
        );
    }

    #[test]
    fn free_text_keeps_the_alias_and_cuts_every_path() {
        let dir = TempDir::new();
        let log = Logger::open_with(&dir.0, MAX_BYTES, home(), false).unwrap();
        log_command_error(
            &log,
            "dev_browse",
            "The folder /home/alex/Projects/Secret Plan is not allowed; /opt/data/x too; see /helper. token=abc",
        );
        let text = read(&log.file(0));
        assert!(text.contains("~/…"), "{text}");
        assert!(text.contains("<path>"), "{text}");
        assert!(text.contains("/<skill>"), "{text}");
        for leaked in ["sam", "Secret", "Projects", "/opt", "abc"] {
            assert!(!text.contains(leaked), "{leaked} leaked: {text}");
        }
    }

    #[test]
    fn the_real_environment_aliases_home_only() {
        // `from_env` reads HOME on Linux; whatever it is, the result never names it.
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return;
        };
        if home.as_os_str().len() < 3 {
            return;
        }
        let r = Redactor::from_env();
        let p = home.join("x");
        assert_eq!(r.path(&p, false), "~/x");
    }
}
