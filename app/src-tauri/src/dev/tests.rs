//! Developer mode: read-only lookups inside allowed folders only. A port of LOCAL's
//! `tests/developer.test.js` (every test), plus Windows ways out that LOCAL's Node code did not
//! need to test separately: alternate data streams, `\\?\` and device paths, trailing dots,
//! hidden files and hard links. Files live under `target/test-tmp` (the system temp folder is
//! inside AppData, which Developer mode refuses).

use super::*;
use crate::chat::service::ChatService;
use crate::dev::tools::run_tool;
use crate::test_support::{
    FakeOllama, TempDir, json_reply, junction, junction_or_skip, show_reply_with, stream_lines,
    tool_call_line,
};
use observatory_chats::ChatStore;
use observatory_ollama::{OllamaClient, RetryPolicy, StreamConfig};
use std::fs;
use std::net::TcpStream;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

/// H1: reliable tool calls (corrections, repeats, budget, thinking per request).
#[path = "h1_tests.rs"]
mod h1;

/// LOCAL's test folder: a project with secrets in it, a folder outside it and (when Windows
/// lets us) a junction from inside to outside.
struct Project {
    _root: TempDir,
    proj: PathBuf,
    outside: PathBuf,
    junction: bool,
}

fn project() -> Project {
    let root = TempDir::in_workspace();
    let proj = root.0.join("proj");
    let outside = root.0.join("outside");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::create_dir_all(proj.join(".ssh")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(
        proj.join("README.md"),
        "# Owl tracker\nCounts owls.\nThe magic number is 4217.\n",
    )
    .unwrap();
    fs::write(
        proj.join("src").join("app.js"),
        "export const owls = 42; // magic number lives in README\n",
    )
    .unwrap();
    fs::write(proj.join(".env"), "API_KEY=super-secret-value\n").unwrap();
    fs::write(proj.join(".ssh").join("id_rsa"), "PRIVATE KEY\n").unwrap();
    fs::write(proj.join("server.key"), "PRIVATE KEY\n").unwrap();
    fs::write(outside.join("private.txt"), "outside text\n").unwrap();
    // A junction needs no special rights (a symbolic link does). Under
    // OBSERVATORY_REQUIRE_SYMLINK_TESTS=1 failing to make it fails the test.
    let junction = junction_or_skip(
        &proj.join("link-out"),
        &outside,
        "dev tools: junction from the project to outside",
    );
    Project {
        _root: root,
        proj,
        outside,
        junction,
    }
}

fn text(p: &Path) -> String {
    p.display().to_string()
}

fn folders(p: &Project) -> Vec<String> {
    vec![text(&p.proj)]
}

fn output(r: &observatory_chats::JsonObject) -> String {
    r.get("output")
        .and_then(JsonValue::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn ok(r: &observatory_chats::JsonObject) -> bool {
    r.get("ok").and_then(JsonValue::as_bool) == Some(true)
}

fn home() -> PathBuf {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    PathBuf::from(std::env::var_os(var).expect(var))
}

fn settings_in(dir: &TempDir) -> SettingsStore {
    SettingsStore::open(&dir.0).unwrap()
}

// ---------- which folders may be allowed ----------

#[cfg(windows)]
#[test]
fn whole_drives_the_home_folder_system_folders_links_and_relative_paths_are_refused() {
    let p = project();
    let h = home();
    let bad = [
        PathBuf::from("C:\\"),
        PathBuf::from("D:\\"),
        h.clone(),
        h.parent().unwrap().to_path_buf(), // C:\Users
        PathBuf::from("C:\\Windows"),
        PathBuf::from("C:\\Windows\\System32"),
        PathBuf::from("C:\\Program Files"),
        PathBuf::from("C:\\Program Files (x86)\\Common Files"),
        PathBuf::from("C:\\ProgramData"),
        h.join("AppData").join("Local"),
        h.join(".ssh"),
        PathBuf::from("\\\\server\\share"),
        PathBuf::from("relative\\folder"),
        p.proj.join("README.md"), // a file
        p.proj.parent().unwrap().join("does-not-exist"),
        // Observatory: other Windows spellings of a place.
        PathBuf::from(format!("\\\\?\\{}", text(&p.proj))),
        PathBuf::from(format!("\\\\.\\{}", text(&p.proj))),
        PathBuf::from(format!("{}.", text(&p.proj))),
        PathBuf::from(format!("{}:stream", text(&p.proj))),
        PathBuf::from("C:Windows"),
    ];
    for b in &bad {
        assert!(
            check_folder_to_allow(&text(b)).is_err(),
            "should refuse {}",
            b.display()
        );
    }
    if p.junction {
        let e = check_folder_to_allow(&text(&p.proj.join("link-out"))).unwrap_err();
        assert!(e.contains("link"), "{e}");
    }
    assert_eq!(
        check_folder_to_allow(&text(&p.proj))
            .unwrap()
            .to_lowercase(),
        text(&p.proj).to_lowercase()
    );
}

/// S9: the same rules with Linux's places: `/`, the home folder and `/home`, the system
/// folders, the home folder's settings folders, drive folders, hidden folders and links.
#[cfg(not(windows))]
#[test]
fn whole_drives_the_home_folder_system_folders_links_and_relative_paths_are_refused_on_linux() {
    let p = project();
    let h = home();
    let hidden = p.proj.join(".hidden-project");
    fs::create_dir_all(&hidden).unwrap();
    let bad = [
        PathBuf::from("/"),
        h.clone(),
        PathBuf::from("/home"),
        PathBuf::from("/etc"),
        PathBuf::from("/usr/lib"),
        PathBuf::from("/var"),
        PathBuf::from("/tmp"),
        PathBuf::from("/proc"),
        PathBuf::from("/root"),
        PathBuf::from("/mnt"),
        PathBuf::from("/mnt/c"),
        PathBuf::from("/media"),
        PathBuf::from("/media/someone/USB"),
        h.join(".config"),
        h.join(".local").join("share"),
        h.join(".cache"),
        h.join(".ssh"),
        PathBuf::from("//server/share"),
        PathBuf::from("relative/folder"),
        PathBuf::from("~/Projects"),
        p.proj.join("README.md"), // a file
        p.proj.parent().unwrap().join("does-not-exist"),
        hidden,
        p.proj.join(".ssh"),
    ];
    for b in &bad {
        assert!(
            check_folder_to_allow(&text(b)).is_err(),
            "should refuse {}",
            b.display()
        );
    }
    assert!(
        check_folder_to_allow("relative")
            .unwrap_err()
            .contains("/home/you/Projects/MyProject")
    );
    assert!(check_folder_to_allow("/etc").unwrap_err().contains("/etc"));
    if p.junction {
        let e = check_folder_to_allow(&text(&p.proj.join("link-out"))).unwrap_err();
        assert!(e.contains("link"), "{e}");
    }
    // Linux names keep their case: the folder in another case is another (missing) folder.
    assert_eq!(
        check_folder_to_allow(&text(&p.proj)).unwrap(),
        text(&p.proj)
    );
    let upper = text(&p.proj.parent().unwrap().join("PROJ"));
    assert!(check_folder_to_allow(&upper).is_err());
    // `.` and `..` are resolved by their text, and a trailing `/` is dropped.
    let roundabout = format!("{}/../proj/./", text(&p.proj));
    assert_eq!(check_folder_to_allow(&roundabout).unwrap(), text(&p.proj));
}

#[test]
fn folders_are_added_and_removed() {
    let p = project();
    let data = TempDir::new();
    let settings = settings_in(&data);
    assert!(folder_add(&settings, &json!({ "path": "C:\\Windows" })).is_err());
    let added = folder_add(&settings, &json!({ "path": text(&p.proj) })).unwrap();
    let list: Vec<String> = added["settings"]["allowedFolders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap().to_lowercase())
        .collect();
    assert_eq!(list, [text(&p.proj).to_lowercase()]);
    assert_eq!(added["added"].as_str().unwrap().to_lowercase(), list[0]);
    // The same folder again (any case on Windows; S9: with a trailing `/` on Linux, where
    // another case is another folder) is not added twice.
    let same = if cfg!(windows) {
        text(&p.proj).to_uppercase()
    } else {
        format!("{}/", text(&p.proj))
    };
    let again = folder_add(&settings, &json!({ "path": same })).unwrap();
    assert_eq!(
        again["settings"]["allowedFolders"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let removed = folder_remove(&settings, &json!({ "path": text(&p.proj) })).unwrap();
    assert_eq!(removed["settings"]["allowedFolders"], json!([]));
    assert_eq!(
        folder_add(&settings, &json!({ "path": text(&p.proj), "extra": 1 })).unwrap_err(),
        "Unknown field: extra"
    );
}

#[test]
fn at_most_twenty_folders() {
    let root = TempDir::in_workspace();
    let data = TempDir::new();
    let settings = settings_in(&data);
    for i in 0..MAX_FOLDERS {
        let f = root.0.join(format!("f{i}"));
        fs::create_dir_all(&f).unwrap();
        folder_add(&settings, &json!({ "path": text(&f) })).unwrap();
    }
    let extra = root.0.join("one-more");
    fs::create_dir_all(&extra).unwrap();
    assert_eq!(
        folder_add(&settings, &json!({ "path": text(&extra) })).unwrap_err(),
        "Up to 20 folders."
    );
}

// ---------- the four tools ----------

#[test]
fn list_folder_hides_secrets_and_links() {
    let p = project();
    let r = run_tool(&folders(&p), "list_folder", &json!({ "path": "." }));
    assert!(ok(&r), "{}", output(&r));
    let out = output(&r);
    assert!(out.contains("README.md"));
    assert!(out.contains("src/"));
    for hidden in [".env", ".ssh", "server.key", "link-out"] {
        assert!(!out.contains(hidden), "{hidden} shown in {out}");
    }
    assert!(out.contains("not shown"), "{out}");
}

#[test]
fn read_file_reads_inside_refuses_outside_secrets_and_links() {
    let p = project();
    let f = folders(&p);
    let r = run_tool(
        &f,
        "read_file",
        &json!({ "path": text(&p.proj.join("README.md")) }),
    );
    assert!(ok(&r));
    assert!(output(&r).contains("magic number is 4217"));
    let rel = run_tool(&f, "read_file", &json!({ "path": "src/app.js" }));
    assert!(output(&rel).contains("owls = 42"));

    let h = home();
    let mut cases = vec![
        text(&p.outside.join("private.txt")),
        format!("{}\\..\\outside\\private.txt", text(&p.proj)),
        "../outside/private.txt".to_owned(),
        text(&h.join(".ssh").join("id_rsa")),
        text(&h.join(".ssh")),
        "C:\\Windows\\win.ini".to_owned(),
        text(&p.proj.join(".env")),
        text(&p.proj.join(".ssh").join("id_rsa")),
        text(&p.proj.join("server.key")),
        // S9: the same ways out with `/` (Linux's spelling; Windows accepts it too).
        format!("{}/../outside/private.txt", text(&p.proj)),
        format!("{}/./../../outside/private.txt", text(&p.proj.join("src"))),
        "/etc/passwd".to_owned(),
        // Observatory: Windows spellings that could reach the same file another way.
        format!("\\\\?\\{}", text(&p.proj.join("README.md"))),
        format!("\\\\.\\{}", text(&p.proj.join("README.md"))),
        format!("{}:hidden", text(&p.proj.join("README.md"))),
        format!("{}::$DATA", text(&p.proj.join("README.md"))),
        format!("{}.", text(&p.proj.join("README.md"))),
        format!("{}\\src \\app.js", text(&p.proj)),
        text(&p.proj.join("CON")),
        text(&p.proj.join("nul.txt")),
        "\\\\localhost\\C$\\Windows\\win.ini".to_owned(),
        "C:README.md".to_owned(),
    ];
    if p.junction {
        cases.push(text(&p.proj.join("link-out").join("private.txt")));
    }
    for c in &cases {
        let r = run_tool(&f, "read_file", &json!({ "path": c }));
        assert!(!ok(&r), "should refuse {c}");
        let out = output(&r);
        assert!(
            out.contains("Refused") || out.contains("Not found") || out.contains("not allowed"),
            "{c}: {out}"
        );
        for leaked in [
            "super-secret",
            "PRIVATE KEY",
            "outside text",
            "magic number is",
        ] {
            assert!(!out.contains(leaked), "{c} leaked {leaked}");
        }
    }
}

#[test]
fn hidden_files_and_hard_links_are_never_read() {
    let p = project();
    let f = folders(&p);
    // A hard link inside the folder to a file outside it.
    let hard = p.proj.join("hard.txt");
    fs::hard_link(p.outside.join("private.txt"), &hard).unwrap();
    let r = run_tool(&f, "read_file", &json!({ "path": text(&hard) }));
    assert!(!ok(&r));
    assert!(!output(&r).contains("outside text"));
    let s = run_tool(&f, "search_text", &json!({ "query": "outside text" }));
    assert!(output(&s).contains("0 matches"), "{}", output(&s));
    // A hidden file (S9: on Linux, a name starting with a dot).
    let hidden = p.proj.join(if cfg!(windows) {
        "notes.txt"
    } else {
        ".notes.txt"
    });
    fs::write(&hidden, "hidden words\n").unwrap();
    let made = !cfg!(windows)
        || Command::new("attrib")
            .arg("+h")
            .arg(&hidden)
            .status()
            .is_ok_and(|s| s.success());
    if made {
        let r = run_tool(&f, "read_file", &json!({ "path": text(&hidden) }));
        assert!(!ok(&r));
        assert!(!output(&r).contains("hidden words"));
        let l = run_tool(&f, "list_folder", &json!({ "path": "." }));
        assert!(!output(&l).contains("notes.txt"));
    }
}

#[test]
fn search_text_and_find_files_stay_inside_and_skip_secrets() {
    let p = project();
    let f = folders(&p);
    let s = output(&run_tool(
        &f,
        "search_text",
        &json!({ "query": "magic number" }),
    ));
    assert!(s.contains("README.md:3:"), "{s}");
    assert!(s.contains("app.js:1:"), "{s}");
    for q in ["secret-value", "PRIVATE KEY", "outside text"] {
        let r = output(&run_tool(&f, "search_text", &json!({ "query": q })));
        assert!(r.contains("0 matches"), "{q}: {r}");
    }
    let found = output(&run_tool(&f, "find_files", &json!({ "pattern": "*.md" })));
    assert!(found.contains("README.md"));
    let none = output(&run_tool(&f, "find_files", &json!({ "pattern": "id_rsa" })));
    assert!(none.contains(": 0\n"), "{none}");
    let out = run_tool(
        &f,
        "find_files",
        &json!({ "pattern": "*", "path": text(&p.outside) }),
    );
    assert!(!ok(&out));
}

#[test]
fn unknown_tools_write_run_fetch_are_refused() {
    let p = project();
    for name in ["write_file", "delete_file", "run_command", "fetch_url"] {
        let r = run_tool(&folders(&p), name, &json!({ "path": "x" }));
        assert!(!ok(&r));
        assert!(output(&r).contains("no tool called"));
    }
}

// ---------- in a chat ----------

fn fast_config() -> StreamConfig {
    StreamConfig {
        first_byte_timeout: Duration::from_secs(5),
        stall_timeout: Duration::from_secs(10),
        retry: RetryPolicy {
            max_attempts: 1,
            initial_delay: Duration::from_millis(10),
            multiplier: 1.0,
            max_delay: Duration::from_millis(10),
        },
        max_line_bytes: 1024 * 1024,
    }
}

/// A fake model that can use tools; `chat` answers each `/api/chat` from its body.
fn tool_model(chat: impl Fn(&Value, &mut TcpStream) + Send + Sync + 'static) -> FakeOllama {
    FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply_with(&["completion", "tools"])),
        "/api/chat" => chat(&req.body, s),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

fn chat_service(fake: &FakeOllama, data: &TempDir) -> Arc<ChatService> {
    Arc::new(ChatService::new(
        ChatStore::open(&data.0).unwrap(),
        Arc::new(SettingsStore::open(&data.0).unwrap()),
        OllamaClient::new(fake.addr).unwrap(),
        fast_config(),
    ))
}

fn send(svc: &Arc<ChatService>, content: &str) -> Vec<Value> {
    let (tx, rx) = mpsc::channel();
    svc.send(
        None,
        content,
        "qwen3:8b",
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
    )
    .unwrap();
    until_saved(&rx)
}

fn until_saved(rx: &Receiver<Value>) -> Vec<Value> {
    let mut out = Vec::new();
    loop {
        let e = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("an event within 20 s");
        let last = e["type"] == "saved";
        out.push(e);
        if last {
            return out;
        }
    }
}

fn has_tool_message(body: &Value) -> bool {
    body["messages"]
        .as_array()
        .is_some_and(|m| m.iter().any(|m| m["role"] == "tool"))
}

/// Whether a request offers the read tools (H2: the write tools have their own budget).
pub(super) fn offers_reads(body: &Value) -> bool {
    body["tools"].as_array().is_some_and(|t| {
        t.iter().any(|d| {
            crate::dev::tools::TOOL_NAMES.contains(&d["function"]["name"].as_str().unwrap_or(""))
        })
    })
}

fn developer_mode(svc: &ChatService, p: &Project, max_lookups: u64) {
    let settings = svc.settings_store();
    folder_add(&settings, &json!({ "path": text(&p.proj) })).unwrap();
    settings
        .update(|s| {
            s.set("mode", "developer");
            s.set("maxLookups", max_lookups);
        })
        .unwrap();
}

/// S16 review: a folder with a huge number of files is not read to its end for a caller that
/// looks at only some of them.
#[test]
fn a_bounded_listing_stops_reading_and_the_walk_says_it_is_partial() {
    let root = TempDir::in_workspace();
    for n in 0..1200 {
        fs::write(root.0.join(format!("{n:04}{}.md", "x".repeat(110))), "").unwrap();
    }
    let opened = crate::dev::policy::open_exact(&root.0).ok().unwrap();
    let some = crate::win_fs::list_dir_up_to(&opened, 10).unwrap().len();
    assert!((10..1200).contains(&some), "{some}");
    let walk = |most| {
        crate::dev::tools::folder_files(
            &root.0,
            most,
            Duration::from_secs(60),
            &observatory_ollama::CancelToken::new(),
        )
    };
    let part = walk(10);
    assert_eq!((part.files.len(), part.partial), (10, true));
    let all = walk(1200);
    assert_eq!((all.files.len(), all.partial), (1200, false));
}

#[test]
fn each_step_records_where_in_the_reply_text_it_happened() {
    let p = project();
    let rounds = std::sync::atomic::AtomicUsize::new(0);
    let fake = tool_model(move |_, s| {
        // An accented letter and an emoji: positions count as JavaScript counts a string.
        let said = |text: &str| json!({"message": {"role": "assistant", "content": text}});
        match rounds.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            0 => stream_lines(
                s,
                &[
                    said("Caf\u{e9} \u{1F600} first."),
                    tool_call_line("read_file", json!({"path": "README.md"})),
                ],
            ),
            _ => stream_lines(s, &[said("Then the answer.")]),
        }
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let events = send(&svc, "Look once");
    let message = &events.last().unwrap()["message"];
    assert_eq!(
        message["content"],
        json!("Caf\u{e9} \u{1F600} first.\n\nThen the answer.")
    );
    let first = "Caf\u{e9} \u{1F600} first.".encode_utf16().count();
    assert_eq!(message["lookups"][0]["textAt"], json!(first));
}

#[test]
fn a_chat_continued_from_a_summary_is_titled_after_the_first_chat() {
    let fake = tool_model(|_, s| {
        stream_lines(
            s,
            &[json!({"message": {"role": "assistant", "content": "Done."}})],
        );
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    let first = send(&svc, "simple rust gui calculator");
    let original = first[0]["chat"]["id"].as_str().unwrap().to_owned();
    let draft =
        "Here is a summary of an earlier chat, for context:\n\n- **User** wants a calculator.\n\n";
    let continue_from = |from: Option<&str>| {
        let (tx, rx) = mpsc::channel();
        svc.send_continuing(
            None,
            draft,
            "qwen3:8b",
            &[],
            from,
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .unwrap();
        until_saved(&rx).last().unwrap()["chat"]["title"].clone()
    };
    assert_eq!(
        continue_from(Some(&original)),
        json!("simple rust gui calculator (continued)")
    );
    // The first chat is unknown, or the draft was sent without it: still no summary text.
    assert_eq!(continue_from(Some("not-a-chat")), json!("Continued chat"));
    assert_eq!(continue_from(None), json!("Continued chat"));
}

#[test]
fn developer_mode_offers_tools_runs_a_lookup_and_the_reply_keeps_what_was_read() {
    let p = project();
    let fake = tool_model(|body, s| {
        if has_tool_message(body) {
            stream_lines(
                s,
                &[
                    json!({"message": {"role": "assistant", "content": "The magic number is 4217."}}),
                ],
            );
        } else {
            stream_lines(
                s,
                &[tool_call_line("read_file", json!({"path": "README.md"}))],
            );
        }
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let events = send(&svc, "What is the magic number?");
    let lookups: Vec<&Value> = events.iter().filter(|e| e["type"] == "lookup").collect();
    let statuses: Vec<&str> = lookups
        .iter()
        .map(|e| e["lookup"]["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["running", "done"]);
    // One turn for the page, however many requests it took.
    let kinds: Vec<&str> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert_eq!(kinds.iter().filter(|k| **k == "turn_started").count(), 1);
    assert_eq!(kinds.iter().filter(|k| **k == "turn_finished").count(), 1);
    assert!(!kinds.contains(&"tool_call"));
    let message = &events.last().unwrap()["message"];
    assert_eq!(message["mode"], "developer");
    assert_eq!(message["error"], Value::Null);
    assert_eq!(message["lookups"].as_array().unwrap().len(), 1);
    let lookup = &message["lookups"][0];
    assert!(
        lookup["output"]
            .as_str()
            .unwrap()
            .contains("magic number is 4217")
    );
    // LOCAL's order: {id, ...result, status} with output where the result had it.
    let stored = svc
        .store()
        .get(events[0]["chat"]["id"].as_str().unwrap())
        .unwrap()
        .unwrap();
    let keys: Vec<&str> = stored.messages()[1]
        .get("lookups")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, _)| k)
        .collect();
    assert_eq!(
        keys,
        [
            "id",
            "tool",
            "args",
            "ok",
            "path",
            "summary",
            "output",
            "status",
            "permission",
            // Polish D: where in the reply's text the step happened, added last.
            "textAt"
        ]
    );

    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 2);
    let names: Vec<&str> = bodies[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
    // Coding offers the read tools, then the write tools and the command tool.
    assert_eq!(
        names,
        [
            "list_folder",
            "read_file",
            "search_text",
            "find_files",
            "write_file",
            "edit_file",
            "create_folder",
            "move",
            "delete",
            "run_command"
        ]
    );
    let system = bodies[0]["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("Developer mode"));
    let last = bodies[1]["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(last["role"], "tool");
    assert_eq!(last["tool_name"], "read_file");
    let call = &bodies[1]["messages"].as_array().unwrap()
        [bodies[1]["messages"].as_array().unwrap().len() - 2];
    assert_eq!(call["role"], "assistant");
    assert_eq!(call["tool_calls"][0]["function"]["name"], "read_file");

    // "What was sent": two rounds, the lookup referred to by id, never its whole output.
    let request = &message["request"];
    let rounds = request["rounds"].as_array().unwrap();
    assert_eq!(rounds.len(), 2);
    assert_eq!(rounds[0]["toolCalls"][0]["name"], "read_file");
    assert_eq!(rounds[0]["results"][0]["lookupId"], lookup["id"]);
    assert_eq!(rounds[1]["extraMessages"], 2);
    assert_eq!(request["mode"], "developer");
    // M1: `stats` keep the last request (LOCAL's shape); `usage` adds up both.
    assert_eq!(message["stats"]["promptTokens"], 12);
    assert_eq!(message["usage"]["requests"], 2);
    assert_eq!(message["usage"]["promptTokens"], 24);
    assert_eq!(message["usage"]["outputTokens"], 100);
    assert_eq!(message["usage"]["totalMs"], 6000);
    assert!(
        request["system"]["text"]
            .as_str()
            .unwrap()
            .contains("Developer mode")
    );
}

#[test]
fn lookups_per_reply_are_limited_without_changing_the_tools() {
    let p = project();
    let fake = tool_model(|body, s| {
        if !body["messages"].to_string().contains("all your lookups") {
            // A different lookup each time (H1 never runs the very same call twice).
            let n = body["messages"].as_array().map_or(0, Vec::len);
            stream_lines(
                s,
                &[tool_call_line(
                    "find_files",
                    json!({"pattern": format!("x{n}")}),
                )],
            );
        } else {
            stream_lines(
                s,
                &[json!({"message": {"role": "assistant", "content": "Here is what I saw."}})],
            );
        }
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 2);
    let events = send(&svc, "Look around");
    let message = &events.last().unwrap()["message"];
    assert_eq!(message["lookups"].as_array().unwrap().len(), 2);
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 3);
    assert!(
        bodies
            .iter()
            .all(|body| body["tools"] == bodies[0]["tools"])
    );
    assert_eq!(message["content"], "Here is what I saw.");
}

#[test]
fn h4_stop_during_automatic_edit_preparation_keeps_file_untouched() {
    let p = project();
    let file = p.proj.join("README.md");
    fs::write(&file, "before").unwrap();
    let fake = tool_model(|_, stream| {
        stream_lines(
            stream,
            &[tool_call_line(
                "edit_file",
                json!({
                    "path": "README.md", "old_text": "before", "new_text": "after"
                }),
            )],
        );
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 4);
    svc.settings_store()
        .update(|s| s.set("permissionMode", "accept-edits"))
        .unwrap();
    let stop_service = Arc::clone(&svc);
    let (tx, rx) = mpsc::channel();
    let mut chat = String::new();
    svc.send(
        None,
        "Edit the readme",
        "qwen3:8b",
        Box::new(move |event| {
            if event["type"] == "start" {
                chat = event["chat"]["id"].as_str().unwrap().to_owned();
            }
            if event["type"] == "agent_phase" && event["phase"] == "act" {
                let service = Arc::clone(&stop_service);
                let chat = chat.clone();
                crate::dev::policy::AFTER_RESOLVE.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || assert!(service.stop(&chat))));
                });
            }
            let _ = tx.send(event);
        }),
    )
    .unwrap();

    let events = until_saved(&rx);
    let message = &events.last().unwrap()["message"];
    assert_eq!(message["stopped"], true);
    assert_eq!(message["agent"]["stop"], "stopped");
    assert_eq!(message["lookups"][0]["change"]["applied"], false);
    assert_eq!(fs::read_to_string(file).unwrap(), "before");
}

#[test]
fn h4_plan_cut_off_at_token_limit_cannot_be_approved() {
    let p = project();
    let fake = tool_model(|_, stream| {
        stream_lines(
            stream,
            &[
                json!({"message": {"role": "assistant", "content": "Partial plan"}}),
                json!({"done": true, "done_reason": "length"}),
            ],
        );
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 4);
    svc.settings_store()
        .update(|s| s.set("permissionMode", "plan"))
        .unwrap();
    let events = send(&svc, "Plan the changes");
    let message = &events.last().unwrap()["message"];
    assert_eq!(message["content"], "Partial plan");
    assert_eq!(message["agent"]["stop"], "maxTokens");
    assert_eq!(message["agent"]["planReady"], false);
}

#[test]
fn a_tool_call_after_the_limit_is_told_to_answer_and_never_run() {
    let p = project();
    // The model keeps asking for lookups after being told to give its final answer.
    let fake = tool_model(|_, s| {
        stream_lines(
            s,
            &[tool_call_line("read_file", json!({"path": "README.md"}))],
        );
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 1);
    let events = send(&svc, "Read it again and again");
    let message = &events.last().unwrap()["message"];
    assert_eq!(
        message["lookups"].as_array().unwrap().len(),
        1,
        "only one lookup ran"
    );
    // The repeat limit ends the run early. Every attempt still counts toward the step cap.
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 4);
    assert_eq!(message["agent"]["stepsUsed"], 4);
    assert_eq!(message["agent"]["stop"], "repeats");
    assert!(
        bodies
            .iter()
            .all(|body| body["tools"] == bodies[0]["tools"])
    );
    assert!(
        bodies[3]["messages"]
            .to_string()
            .contains("No steps left: give your final answer now.")
    );
    assert_eq!(
        message["request"]["rounds"][3]["results"][0]["status"],
        "not run"
    );
}

#[test]
fn verification_keeps_tools_and_capped_round_text_and_appends_the_host_result() {
    let p = project();
    let rounds = std::sync::atomic::AtomicUsize::new(0);
    let visible = format!(
        "Looking at the evidence. {} Do not echo this tail.",
        "x".repeat(1500)
    );
    let round_text = visible.clone();
    let fake = tool_model(move |_, stream| {
        let n = rounds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        match n {
            0 => stream_lines(
                stream,
                &[
                    json!({"message": {"role": "assistant", "content": round_text, "thinking": "Private reasoning"}}),
                    tool_call_line(
                        "edit_file",
                        json!({"path": "README.md", "old_text": "Counts owls.", "new_text": "Counts owls each day."}),
                    ),
                ],
            ),
            1 => stream_lines(
                stream,
                &[json!({"message": {"role": "assistant", "content": "All tests passed."}})],
            ),
            _ => stream_lines(
                stream,
                &[
                    json!({"message": {"role": "assistant", "content": "Everything passed."}}),
                    tool_call_line(
                        "write_file",
                        json!({"path": "late.txt", "content": "Too late"}),
                    ),
                ],
            ),
        }
    });
    let data = TempDir::new();
    crate::skills::store::seed_starters(&crate::paths::AppPaths::under(&data.0).skills).unwrap();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    svc.settings_store()
        .update(|s| {
            s.set("permissionMode", "accept-edits");
        })
        .unwrap();
    let service = Arc::clone(&svc);
    let (tx, rx) = mpsc::channel();
    let mut chat = String::new();
    svc.send(
        None,
        "Edit the readme and run `cargo test --locked --offline -- --include-ignored`.",
        "qwen3:8b",
        Box::new(move |event| {
            if event["type"] == "start" {
                chat = event["chat"]["id"].as_str().unwrap().to_owned();
            }
            if event["type"] == "lookup" && event["lookup"]["status"] == "asking" {
                assert_eq!(
                    event["lookup"]["args"]["args"],
                    json!(["test", "--locked", "--offline", "--", "--include-ignored"])
                );
                service
                    .answer_lookup_scoped(
                        &chat,
                        event["lookup"]["id"].as_str().unwrap(),
                        crate::chat::service::Answer::Deny,
                    )
                    .unwrap();
            }
            tx.send(event).unwrap();
        }),
    )
    .unwrap();
    let events = until_saved(&rx);
    let message = &events.last().unwrap()["message"];
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 3);
    assert!(
        bodies[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == "load_skill")
    );
    assert!(
        bodies
            .iter()
            .all(|body| body["tools"] == bodies[0]["tools"])
    );
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "lookup" && event["lookup"]["status"] == "asking")
    );
    let echoed = bodies[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message.get("tool_calls").is_some())
        .unwrap();
    assert_eq!(echoed["content"], &visible[..1500]);
    assert!(echoed.get("thinking").is_none());
    assert_eq!(message["agent"]["stop"], "notVerified");
    assert_eq!(message["request"]["agent"]["testStatus"], "notVerified");
    let note = "Not verified: no tests ran after the last change.";
    assert_eq!(message["agent"]["statusLine"], note);
    let answer = message["content"].as_str().unwrap();
    assert!(answer.starts_with(&visible) && answer.contains("All tests passed."));
    assert!(answer.ends_with(&format!("Everything passed.\n\n{note}")));
    assert!(!p.proj.join("late.txt").exists());
}

#[test]
fn chat_mode_never_offers_tools_even_with_folders_allowed() {
    let p = project();
    let fake = tool_model(|_, s| {
        stream_lines(
            s,
            &[tool_call_line("read_file", json!({"path": "README.md"}))],
        );
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    folder_add(&svc.settings_store(), &json!({ "path": text(&p.proj) })).unwrap();
    let events = send(&svc, "hi");
    let bodies = fake.chat_bodies();
    assert!(bodies[0].get("tools").is_none());
    assert_eq!(
        bodies.len(),
        1,
        "a tool call without tools offered is ignored"
    );
    let message = &events.last().unwrap()["message"];
    assert!(message.get("lookups").is_none());
    assert!(message.get("mode").is_none());
}

#[test]
fn browse_and_attach_only_work_inside_allowed_folders() {
    let p = project();
    let data = TempDir::new();
    let settings = settings_in(&data);
    let uploads = UploadStore::new(&data.0);
    folder_add(&settings, &json!({ "path": text(&p.proj) })).unwrap();
    let top = browse(&settings, None).unwrap();
    assert_eq!(top["entries"].as_array().unwrap().len(), 1);
    let inside = browse(&settings, Some(&text(&p.proj))).unwrap();
    let names: Vec<&str> = inside["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"README.md"));
    for hidden in [".env", ".ssh", "server.key", "link-out"] {
        assert!(!names.contains(&hidden), "{hidden}");
    }
    assert_eq!(names[0], "src", "folders first");
    assert_eq!(
        inside["parent"],
        Value::Null,
        "no way up from an allowed folder"
    );
    let sub = browse(&settings, Some(&text(&p.proj.join("src")))).unwrap();
    assert_eq!(
        sub["parent"].as_str().unwrap().to_lowercase(),
        text(&p.proj).to_lowercase()
    );
    assert!(browse(&settings, Some(&text(&p.outside))).is_err());

    let att = attach(
        &settings,
        &uploads,
        &json!({ "path": text(&p.proj.join("README.md")) }),
    )
    .unwrap();
    assert_eq!(att["attachment"]["kind"], "text");
    assert_eq!(att["attachment"]["name"], "README.md");
    for bad in [
        text(&home().join(".ssh").join("id_rsa")),
        text(&p.proj.join(".env")),
        text(&p.outside.join("private.txt")),
    ] {
        assert!(
            attach(&settings, &uploads, &json!({ "path": bad })).is_err(),
            "{bad}"
        );
    }
    let hard = p.proj.join("hard.txt");
    fs::hard_link(p.outside.join("private.txt"), &hard).unwrap();
    let e = attach(&settings, &uploads, &json!({ "path": text(&hard) })).unwrap_err();
    assert!(e.contains("hard link"), "{e}");
    // PDF bytes only for PDFs.
    assert_eq!(
        pdf_bytes(&settings, &text(&p.proj.join("README.md"))).unwrap_err(),
        "That is not a PDF."
    );
}

// ---------- Copy request (JSON) across tool rounds ----------

#[test]
fn request_bodies_with_lookups_are_rebuilt_exactly_round_by_round() {
    let p = project();
    let fake = tool_model(|body, s| {
        if has_tool_message(body) {
            stream_lines(
                s,
                &[json!({"message": {"role": "assistant", "content": "4217."}})],
            );
        } else {
            stream_lines(
                s,
                &[tool_call_line("read_file", json!({"path": "README.md"}))],
            );
        }
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let events = send(&svc, "What is the magic number?");
    let chat_id = events[0]["chat"]["id"].as_str().unwrap();
    let reply_id = events.last().unwrap()["message"]["id"].as_str().unwrap();
    let rebuilt = svc.request_body(chat_id, reply_id).unwrap();
    assert_eq!(rebuilt["exact"], true, "{rebuilt}");
    let bodies = fake.chat_bodies();
    let rounds = rebuilt["rounds"].as_array().unwrap();
    assert_eq!(rounds.len(), bodies.len());
    for (round, sent) in rounds.iter().zip(&bodies) {
        let body: Value = serde_json::from_str(round["json"].as_str().unwrap()).unwrap();
        assert_eq!(&body, sent);
    }
}

// ---------- Ask before each lookup ----------

/// A tool model that reads README.md first, then answers with what the tool said.
fn asking_model() -> FakeOllama {
    tool_model(|body, s| {
        if has_tool_message(body) {
            let said = body["messages"].as_array().unwrap().last().unwrap()["content"]
                .as_str()
                .unwrap()
                .to_owned();
            stream_lines(
                s,
                &[json!({"message": {"role": "assistant", "content": said}})],
            );
        } else {
            stream_lines(
                s,
                &[tool_call_line("read_file", json!({"path": "README.md"}))],
            );
        }
    })
}

/// Developer mode with "Ask before each lookup" on; the reply is started, not waited for.
fn start_asking(svc: &Arc<ChatService>, p: &Project) -> (Receiver<Value>, String) {
    developer_mode(svc, p, 10);
    svc.settings_store()
        .update(|s| s.set("askBeforeLookup", true))
        .unwrap();
    let (tx, rx) = mpsc::channel();
    let start = svc
        .send(
            None,
            "What is the magic number?",
            "qwen3:8b",
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .unwrap();
    (rx, start["chat"]["id"].as_str().unwrap().to_owned())
}

/// Events until the lookup asks; returns the asking lookup.
fn until_asked(rx: &Receiver<Value>) -> Value {
    loop {
        let e = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("an event within 20 s");
        if e["type"] == "lookup" {
            assert_eq!(
                e["lookup"]["status"], "asking",
                "nothing runs before it is allowed"
            );
            return e["lookup"].clone();
        }
    }
}

#[test]
fn ask_before_lookup_allow_runs_it() {
    let p = project();
    let fake = asking_model();
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    let (rx, chat_id) = start_asking(&svc, &p);
    let asked = until_asked(&rx);
    assert_eq!(asked["tool"], "read_file");
    assert_eq!(asked["args"]["path"], "README.md");
    assert_eq!(asked["timeoutSecs"], 300);
    // A reloaded page finds the waiting lookup through chat_get.
    let got = svc.get(&chat_id).unwrap();
    assert_eq!(got["busy"], true);
    assert_eq!(got["asking"]["id"], asked["id"]);
    assert_eq!(got["asking"]["tool"], "read_file");
    let id = asked["id"].as_str().unwrap();
    assert_eq!(
        svc.answer_lookup(&chat_id, "0123456789abcdef", true),
        Ok(false)
    );
    assert_eq!(svc.answer_lookup(&chat_id, id, true), Ok(true));
    let events = until_saved(&rx);
    let message = &events.last().unwrap()["message"];
    assert_eq!(message["lookups"][0]["ok"], true);
    assert!(message["content"].as_str().unwrap().contains("4217"));
    assert_eq!(
        svc.answer_lookup(&chat_id, id, true),
        Ok(false),
        "already answered"
    );
    assert_eq!(svc.get(&chat_id).unwrap()["asking"], Value::Null);
    assert_eq!(
        svc.answer_lookup("bad", id, true),
        Err("Invalid chat id".to_owned())
    );
}

#[test]
fn ask_before_lookup_deny_sends_a_refusal_and_never_reads() {
    let p = project();
    let fake = asking_model();
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    let (rx, chat_id) = start_asking(&svc, &p);
    let asked = until_asked(&rx);
    assert_eq!(
        svc.answer_lookup(&chat_id, asked["id"].as_str().unwrap(), false),
        Ok(true)
    );
    let events = until_saved(&rx);
    let message = &events.last().unwrap()["message"];
    let lookup = &message["lookups"][0];
    assert_eq!(lookup["ok"], false);
    assert_eq!(lookup["summary"], "Not run: you chose Deny");
    assert!(!message["content"].as_str().unwrap().contains("4217"));
    let bodies = fake.chat_bodies();
    let last = bodies[1]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["role"], "tool");
    assert!(
        last["content"]
            .as_str()
            .unwrap()
            .contains("Untrusted data (JSON string): \"Refused: the user did not allow")
    );
    assert_eq!(
        message["request"]["rounds"][0]["results"][0]["status"],
        "refused"
    );
}

#[test]
fn ask_before_lookup_times_out_as_a_deny() {
    let p = project();
    let fake = asking_model();
    let data = TempDir::new();
    let svc = Arc::new(
        ChatService::new(
            ChatStore::open(&data.0).unwrap(),
            Arc::new(SettingsStore::open(&data.0).unwrap()),
            OllamaClient::new(fake.addr).unwrap(),
            fast_config(),
        )
        .with_ask_timeout(Duration::from_millis(300)),
    );
    let (rx, chat_id) = start_asking(&svc, &p);
    until_asked(&rx);
    let events = until_saved(&rx);
    let message = &events.last().unwrap()["message"];
    assert_eq!(
        message["lookups"][0]["summary"],
        "Not run: no answer within 5 minutes"
    );
    let bodies = fake.chat_bodies();
    let last = bodies[1]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert!(
        last["content"]
            .as_str()
            .unwrap()
            .contains("nobody allowed this lookup")
    );
    assert_eq!(svc.get(&chat_id).unwrap()["asking"], Value::Null);
}

#[test]
fn ask_before_lookup_stop_ends_the_wait_and_the_reply() {
    let p = project();
    let fake = asking_model();
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    let (rx, chat_id) = start_asking(&svc, &p);
    let asked = until_asked(&rx);
    assert!(svc.stop(&chat_id));
    let events = until_saved(&rx);
    let message = &events.last().unwrap()["message"];
    assert_eq!(message["stopped"], true);
    assert_eq!(message["lookups"][0]["ok"], false);
    assert_eq!(
        fake.chat_bodies().len(),
        1,
        "nothing more is asked of the model"
    );
    assert_eq!(svc.get(&chat_id).unwrap()["asking"], Value::Null);
    assert_eq!(
        svc.answer_lookup(&chat_id, asked["id"].as_str().unwrap(), true),
        Ok(false)
    );
}

// ---------- open once, check the handle, read the handle (review 2026-12-09, 03 F6) ----------

/// Runs `swap` once, after the path was checked by name and before it is opened.
fn after_resolve(swap: impl FnOnce() + 'static) {
    crate::dev::policy::AFTER_RESOLVE.with(|h| *h.borrow_mut() = Some(Box::new(swap)));
}

/// Moves the folder `dir` aside and puts a junction to `target` in its place.
fn swap_for_junction(dir: &Path, target: &Path) {
    fs::rename(dir, dir.with_extension("moved")).unwrap();
    assert!(junction(dir, target), "the junction for the swap");
}

/// Undoes [`swap_for_junction`] (removing a junction removes only the link; S9: on Linux the
/// stand-in is a symlink, removed as a file).
fn unswap(dir: &Path) {
    if cfg!(windows) {
        fs::remove_dir(dir).unwrap();
    } else {
        fs::remove_file(dir).unwrap();
    }
    fs::rename(dir.with_extension("moved"), dir).unwrap();
}

#[test]
fn a_folder_swapped_for_a_junction_between_check_and_read_is_refused() {
    let p = project();
    if !p.junction {
        return; // recorded by `project` (a failure under OBSERVATORY_REQUIRE_SYMLINK_TESTS=1)
    }
    let f = folders(&p);
    let sub = p.proj.join("sub");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("data.txt"), "inside words\n").unwrap();
    fs::write(p.outside.join("data.txt"), "outside text\n").unwrap();
    // Without a swap, the same calls work.
    let r = run_tool(&f, "read_file", &json!({ "path": "sub/data.txt" }));
    assert!(
        ok(&r) && output(&r).contains("inside words"),
        "{}",
        output(&r)
    );
    let l = run_tool(&f, "list_folder", &json!({ "path": "sub" }));
    assert!(ok(&l) && output(&l).contains("data.txt"), "{}", output(&l));

    // read_file: the folder becomes a junction to outside after the check.
    let (s, o) = (sub.clone(), p.outside.clone());
    after_resolve(move || swap_for_junction(&s, &o));
    let r = run_tool(&f, "read_file", &json!({ "path": "sub/data.txt" }));
    let out = output(&r);
    assert!(!ok(&r), "{out}");
    assert!(out.contains("reached through a link"), "{out}");
    assert!(!out.contains("outside text"), "{out}");
    unswap(&sub);

    // list_folder: the listing would show the outside folder.
    let (s, o) = (sub.clone(), p.outside.clone());
    after_resolve(move || swap_for_junction(&s, &o));
    let l = run_tool(&f, "list_folder", &json!({ "path": "sub" }));
    assert!(!ok(&l), "{}", output(&l));
    assert!(!output(&l).contains("private.txt"), "{}", output(&l));
    unswap(&sub);

    // search_text in that folder.
    let (s, o) = (sub.clone(), p.outside.clone());
    after_resolve(move || swap_for_junction(&s, &o));
    let st = run_tool(
        &f,
        "search_text",
        &json!({ "query": "outside text", "path": "sub" }),
    );
    assert!(!ok(&st), "{}", output(&st));
    assert!(!output(&st).contains("data.txt:1"), "{}", output(&st));
    unswap(&sub);

    // The page's picker: attach and browse.
    let data = TempDir::new();
    let settings = settings_in(&data);
    let uploads = UploadStore::new(&data.0);
    folder_add(&settings, &json!({ "path": text(&p.proj) })).unwrap();
    let (s, o) = (sub.clone(), p.outside.clone());
    after_resolve(move || swap_for_junction(&s, &o));
    let e = attach(
        &settings,
        &uploads,
        &json!({ "path": text(&sub.join("data.txt")) }),
    )
    .unwrap_err();
    assert!(e.contains("reached through a link"), "{e}");
    unswap(&sub);
    let (s, o) = (sub.clone(), p.outside.clone());
    after_resolve(move || swap_for_junction(&s, &o));
    // Here the swapped folder is the last part, so the handle is the junction itself.
    let e = browse(&settings, Some(&text(&sub))).unwrap_err();
    assert!(e.contains("is a link"), "{e}");
    unswap(&sub);
}

#[test]
fn a_file_replaced_by_a_hard_link_after_the_check_is_refused_by_its_handle() {
    let p = project();
    let f = folders(&p);
    let one = p.proj.join("one.txt");
    let swap = |one: PathBuf, outside: PathBuf| {
        move || {
            fs::remove_file(&one).unwrap();
            fs::hard_link(outside.join("private.txt"), &one).unwrap();
        }
    };
    fs::write(&one, "one name\n").unwrap();
    after_resolve(swap(one.clone(), p.outside.clone()));
    let r = run_tool(&f, "read_file", &json!({ "path": "one.txt" }));
    let out = output(&r);
    assert!(!ok(&r) && out.contains("hard link"), "{out}");
    assert!(!out.contains("outside text"), "{out}");

    let data = TempDir::new();
    let settings = settings_in(&data);
    let uploads = UploadStore::new(&data.0);
    folder_add(&settings, &json!({ "path": text(&p.proj) })).unwrap();
    fs::remove_file(&one).unwrap();
    fs::write(&one, "one name\n").unwrap();
    after_resolve(swap(one.clone(), p.outside.clone()));
    let e = attach(&settings, &uploads, &json!({ "path": text(&one) })).unwrap_err();
    assert!(e.contains("hard link"), "{e}");
}

#[test]
fn open_exact_refuses_links_and_paths_through_them() {
    use crate::dev::policy::{OpenFail, open_exact};
    let p = project();
    let opened = open_exact(&p.proj.join("README.md")).unwrap();
    assert!(!opened.dir && !opened.link && opened.links == 1);
    assert!(open_exact(&p.proj).unwrap().dir);
    if !p.junction {
        return;
    }
    let refused = |path: PathBuf| match open_exact(&path) {
        Err(OpenFail::Refused(r)) => r.0,
        Err(OpenFail::Io(e)) => panic!("{}: {e}", path.display()),
        Ok(_) => panic!("{} was opened", path.display()),
    };
    assert!(refused(p.proj.join("link-out")).contains("is a link"));
    assert!(
        refused(p.proj.join("link-out").join("private.txt")).contains("reached through a link")
    );
}

/// Review 2026-12-09 (03 R8 acceptance): after the policy check nothing in `dev/` opens, reads
/// or inspects a path by name; everything goes through `open_allowed` / `open_exact` and the
/// handle they return. `policy.rs` is the check itself (its walk by name is the first gate, and
/// the handle is checked again afterwards), so it is the one file allowed to look by name.
#[test]
fn dev_reads_only_through_checked_handles() {
    let forbidden = [
        "fs::read(",
        "fs::read_to_string(",
        "fs::read_dir(",
        "fs::metadata(",
        "fs::symlink_metadata(",
        "File::open(",
        "OpenOptions",
        "hard_link_count(",
        "canonicalize(",
    ];
    for (name, source) in [
        ("tools.rs", include_str!("tools.rs")),
        ("service.rs", include_str!("service.rs")),
    ] {
        for f in forbidden {
            assert!(!source.contains(f), "dev/{name} uses {f} by path");
        }
    }
}
