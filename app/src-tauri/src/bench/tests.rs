//! The bench runner against the fake Ollama (never the real one): it drives the app's turn
//! loop, reads the request record back into its report, counts format errors, stops a reply
//! at its time limit and refuses the owner's data folder.

use super::*;
use crate::test_support::{
    FakeOllama, TempDir, chunk_line, done_line, end_chunks, json_reply, show_reply_with,
    stream_head, stream_lines, tool_call_line,
};
use std::fs;
use std::net::TcpStream;

fn tool_model(chat: impl Fn(&Value, &mut TcpStream) + Send + Sync + 'static) -> FakeOllama {
    FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply_with(&["completion", "tools"])),
        "/api/chat" => chat(&req.body, s),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

fn tool_rounds(body: &Value) -> usize {
    body["messages"]
        .as_array()
        .map_or(0, |m| m.iter().filter(|m| m["role"] == "tool").count())
}

#[test]
fn the_bench_keeps_the_hosts_stop_reason_and_counts_the_step_ceiling() {
    let report = report_of(&json!({
        "content": "The model's answer",
        "agent": {"stop": "outOfSteps", "testStatus": "partial"},
        "request": {"rounds": []},
    }));
    assert_eq!(report["stop_reason"], "outOfSteps");
    assert_eq!(report["budget_hit"], true);
    assert_eq!(report["agent"]["testStatus"], "partial");
}

#[test]
fn bench_approves_supported_test_args_only_in_the_task_root() {
    let work = task("Run the tests.", Duration::from_secs(5));
    let root = &work.spec.workspace;
    let mut ask = json!({
        "scope": {"kind": "command"},
        "args": {"cwd": root, "program": "python", "args": ["-m", "pytest", "-v", "--tb=short"]}
    });
    assert!(command_inside(&ask, root, Approvals::Strict));
    ask["args"]["cwd"] = json!(root.join("src"));
    assert!(!command_inside(&ask, root, Approvals::Strict));
    ask["args"]["cwd"] = json!(root);
    ask["args"]["args"] = json!(["-m", "pytest", "-p", "unapproved-plugin"]);
    assert!(!command_inside(&ask, root, Approvals::Strict));
    ask["args"]["args"] = json!(["-m", "pytest", "-q", "x.py"]);
    assert!(!command_inside(&ask, root, Approvals::Strict));
    ask["args"]["program"] = json!("cargo");
    ask["args"]["args"] = json!(["test", "--locked", "--offline", "--", "--include-ignored"]);
    assert!(command_inside(&ask, root, Approvals::Strict));
    ask["args"]["cwd"] = json!(root.join("src"));
    assert!(!command_inside(&ask, root, Approvals::Strict));
}

#[test]
fn bench_owner_approves_test_and_build_commands_in_the_workspace() {
    let work = task("Run the tests.", Duration::from_secs(5));
    let root = &work.spec.workspace;
    let src = root.join("src");
    fs::write(root.join("verify.py"), "").unwrap();
    fs::write(src.join("verify.cjs"), "").unwrap();
    let cases: [(&Path, &str, &[&str]); 10] = [
        (
            root,
            "python",
            &["-m", "pytest", "-q", "food_chain_test.py"],
        ),
        (
            root,
            "python",
            &["-m", "pytest", "-v", "file.py::Test::test_x"],
        ),
        (&src, "PYTHON.EXE", &["-m", "pytest", "-c", "pytest.ini"]),
        (root, "cargo", &["build", "--offline"]),
        (root, "node", &["--test", "test/receipt.test.js"]),
        (root, "python", &["verify.py"]),
        (&src, "python", &["-m", "py_compile", "main.py"]),
        (&src, "python", &["../verify.py", "--quiet"]),
        (&src, "node", &["verify.cjs", "--quiet"]),
        (&src, "pytest", &["-q", "test.py"]),
    ];
    for (cwd, program, args) in cases {
        let ask = json!({"scope": {"kind": "command"}, "args": {"cwd": cwd, "program": program, "args": args}});
        assert!(command_inside(&ask, root, Approvals::Owner), "{ask}");
    }
}

#[test]
fn bench_owner_refuses_inline_code_shells_and_outside_paths() {
    let work = task("Run the tests.", Duration::from_secs(5));
    let root = &work.spec.workspace;
    let outside = &work._root.0;
    fs::write(outside.join("outside.py"), "").unwrap();
    let cases: [(&Path, &str, &[&str]); 8] = [
        (root, "python", &["-c", "print(1)"]),
        (root, "node", &["-e", "1"]),
        (root, "node", &["--test", "--eval=1"]),
        (root, "node", &["--test", "--print", "1"]),
        (root, "cmd", &["/c", "echo"]),
        (root, "npm", &["test"]),
        (outside, "cargo", &["test"]),
        (root, "python", &["../outside.py"]),
    ];
    for (cwd, program, args) in cases {
        let ask = json!({"scope": {"kind": "command"}, "args": {"cwd": cwd, "program": program, "args": args}});
        assert!(!command_inside(&ask, root, Approvals::Owner), "{ask}");
    }
}

struct Task {
    _root: TempDir,
    _data: TempDir,
    spec: Spec,
}

fn task(prompt: &str, timeout: Duration) -> Task {
    let root = TempDir::in_workspace();
    let proj = root.0.join("proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(
        proj.join("notes.txt"),
        "line one\nThe code word is HERON.\n",
    )
    .unwrap();
    fs::write(proj.join("src").join("main.py"), "print('hi')\n").unwrap();
    let data = TempDir::new();
    let spec = Spec {
        model: "qwen3:8b".to_owned(),
        prompt: prompt.to_owned(),
        workspace: proj,
        data_dir: data.0.join("data"),
        out: data.0.join("report.json"),
        timeout,
        first_run: false,
        max_lookups: None,
        tools: None,
        effort: Default::default(),
        mode: Default::default(),
        approvals: Default::default(),
        ollama_port: None,
    };
    Task {
        _root: root,
        _data: data,
        spec,
    }
}

#[test]
fn a_task_runs_through_the_real_turn_loop_and_is_reported() {
    let fake = tool_model(|body, s| match tool_rounds(body) {
        0 => stream_lines(
            s,
            &[tool_call_line("read_file", json!({"path": "notes.txt"}))],
        ),
        _ => stream_lines(
            s,
            &[json!({"message": {"role": "assistant", "content": "The code word is HERON."}})],
        ),
    });
    let t = task("What is the code word?", Duration::from_secs(30));
    let report = run(&t.spec, fake.addr, false).unwrap();
    assert_eq!(report["answer"], "The code word is HERON.");
    assert_eq!(report["mode"], "developer");
    assert_eq!(report["steps"], 2);
    assert_eq!(report["tool_calls"], 1);
    assert_eq!(report["format_errors"], 0);
    assert_eq!(report["calls"][0]["name"], "read_file");
    assert_eq!(report["calls"][0]["args"]["path"], "notes.txt");
    assert_eq!(report["calls"][0]["status"], "done");
    // The fake's done line counts 12 in and 50 out per request.
    assert_eq!(report["tokens_in"], 24);
    assert_eq!(report["tokens_out"], 100);
    assert_eq!(report["timed_out"], false);
    // What was sent and the transcript come from the reply's own record.
    assert!(report["sent"]["options"].is_object());
    assert!(
        report["transcript"]["system"]["text"]
            .as_str()
            .unwrap()
            .contains("Developer mode")
    );
    assert_eq!(report["transcript"]["rounds"].as_array().unwrap().len(), 2);
    assert!(report["first_output_ms"].as_u64().is_some());
    // The app's request: its tools (H2: the write tools too) and load_skill (the starter skills were seeded).
    let bodies = fake.chat_bodies();
    let names: Vec<&str> = bodies[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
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
            "run_command",
            "load_skill"
        ]
    );
    // No num_ctx or other option from the bench: the model's own settings apply.
    assert!(
        bodies[0]
            .get("options")
            .is_none_or(|o| o.get("num_ctx").is_none())
    );
}

#[test]
fn first_run_uses_fresh_coding_settings() {
    let fake = tool_model(|_, s| {
        stream_lines(
            s,
            &[json!({"message": {"role": "assistant", "content": "Hello"}})],
        );
    });
    let mut t = task("Say hello", Duration::from_secs(30));
    t.spec.first_run = true;
    t.spec.effort = crate::dev::effort::Effort::High;
    t.spec.max_lookups = Some(50);
    t.spec.tools = Some(json!({"thinking": "on"}));
    let report = run(&t.spec, fake.addr, false).unwrap();
    assert_eq!(report["mode"], "developer");
    assert_eq!(report["answer"], "Hello");
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 1);
    let names: Vec<_> = bodies[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"read_file"));
    assert!(names.contains(&"write_file"));
    assert!(names.contains(&"load_skill"));
    assert!(bodies[0]["options"].get("num_ctx").is_none());
    let settings = SettingsStore::open(&AppPaths::under(&t.spec.data_dir).data)
        .unwrap()
        .get()
        .unwrap();
    assert_eq!(settings.max_lookups(), 20);
    assert!(settings.get(crate::dev::effort::DEFAULT_KEY).is_none());
    assert!(settings.per_model().is_empty());
}

#[test]
fn large_turn_keeps_call_arguments_in_the_bench_report() {
    let fake = tool_model(|body, s| {
        if tool_rounds(body) != 0 {
            stream_lines(
                s,
                &[json!({"message": {"role": "assistant", "content": "Done."}})],
            );
            return;
        }
        let content = "a".repeat(crate::chat::request_record::MAX_RECORD_BYTES / 2);
        let calls = ["first.txt", "second.txt"].map(|path| {
            json!({"function": {"name": "write_file", "arguments": {"path": path, "content": content}}})
        });
        stream_lines(
            s,
            &[json!({"message": {"role": "assistant", "tool_calls": calls}})],
        );
    });
    let t = task("Create the two files", Duration::from_secs(30));
    let report = run(&t.spec, fake.addr, false).unwrap();
    assert_eq!(report["tool_calls"], 2);
    assert_eq!(report["format_errors"], 0);
    for (call, path) in report["calls"]
        .as_array()
        .unwrap()
        .iter()
        .zip(["first.txt", "second.txt"])
    {
        assert_eq!(call["args"]["path"], path);
        assert_eq!(call["status"], "done");
    }
    let capped = crate::chat::request_record::bounded(report["transcript"].clone());
    assert!(capped["rounds"][0]["toolCalls"][0]["args"].is_null());
}

#[test]
fn malformed_calls_are_counted_by_kind() {
    let fake = tool_model(|body, s| match tool_rounds(body) {
        0 => stream_lines(
            s,
            &[
                json!({"message": {"role": "assistant", "content": "", "tool_calls": [
                    {"function": {"name": "read_file", "arguments": "{not json"}},
                    {"function": {"name": "run_shell", "arguments": {"command": "x"}}},
                    {"function": {"name": "search_text", "arguments": {}}},
                    {"function": {"name": "read_file", "arguments": {"path": "notes.txt", "start_line": "two"}}},
                    {"function": {"name": "find_files", "arguments": {"pattern": "*.py"}}},
                ]}}),
            ],
        ),
        _ => stream_lines(
            s,
            &[json!({"message": {"role": "assistant", "content": "Done."}})],
        ),
    });
    let t = task("Look around", Duration::from_secs(30));
    let report = run(&t.spec, fake.addr, false).unwrap();
    assert_eq!(report["tool_calls"], 5);
    assert_eq!(report["format_errors"], 4, "{report:#}");
    let kinds = &report["format_error_kinds"];
    assert_eq!(kinds["bad_json"], 1);
    assert_eq!(kinds["unknown_tool"], 1);
    assert_eq!(kinds["missing_argument"], 1);
    assert_eq!(kinds["wrong_type"], 1);
    assert_eq!(report["calls"][4]["format_error"], Value::Null);
    assert_eq!(report["calls"][4]["status"], "done");
}

#[test]
fn a_reply_past_its_time_limit_is_stopped_and_reported() {
    let fake = tool_model(|_, s| {
        stream_head(s);
        for _ in 0..100 {
            let line = json!({"message": {"role": "assistant", "content": "word "}});
            if chunk_line(s, line).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = chunk_line(s, done_line());
        end_chunks(s);
    });
    // The stream lasts 5 s. The limit leaves a busy CI runner time to deliver the first words
    // (600 ms was too tight there and the answer came back empty).
    let t = task("Talk", Duration::from_millis(2000));
    let report = run(&t.spec, fake.addr, false).unwrap();
    assert_eq!(report["timed_out"], true);
    assert_eq!(report["stopped"], true);
    assert!(report["answer"].as_str().unwrap().starts_with("word"));
}

#[test]
fn the_owners_data_folder_and_used_folders_are_refused() {
    let real = [PathBuf::from(if cfg!(windows) {
        "C:\\Users\\me\\AppData\\Roaming\\com.zead.observatory"
    } else {
        "/home/me/.local/share/com.zead.observatory"
    })];
    let inside = real[0].join("bench");
    assert!(check_data_dir(&real[0], &real).is_err());
    assert!(check_data_dir(&inside, &real).is_err());
    assert!(check_data_dir(real[0].parent().unwrap(), &real).is_err());
    assert!(check_data_dir(Path::new("relative"), &real).is_err());
    let used = TempDir::new();
    fs::create_dir_all(&used.0).unwrap();
    assert!(check_data_dir(&used.0, &real).is_ok());
    fs::write(used.0.join("x"), "x").unwrap();
    let e = check_data_dir(&used.0, &real).unwrap_err();
    assert!(e.contains("not empty"), "{e}");
}

#[test]
fn a_folder_the_policy_refuses_is_never_used() {
    let fake = tool_model(|_, s| stream_lines(s, &[]));
    let mut t = task("x", Duration::from_secs(5));
    // The system temp folder is inside AppData (Windows) or /tmp (Linux): both refused.
    let refused = TempDir::new();
    fs::create_dir_all(&refused.0).unwrap();
    t.spec.workspace = refused.0.clone();
    let e = run(&t.spec, fake.addr, false).unwrap_err();
    assert!(e.contains("folder policy"), "{e}");
    assert!(fake.chat_bodies().is_empty());
}

#[test]
fn a_spec_is_read_from_json() {
    let s = Spec::from_json(&json!({
        "model": "m:1", "prompt": "p", "workspace": "D:\\w", "data_dir": "D:\\d",
        "out": "D:\\o.json", "timeout_secs": 7
    }))
    .unwrap();
    assert_eq!(s.timeout, Duration::from_secs(7));
    assert_eq!(s.max_lookups, None);
    assert_eq!(s.approvals, Approvals::Strict);
    assert_eq!(s.ollama_addr(), SocketAddr::from(([127, 0, 0, 1], 11434)));
    assert!(Spec::from_json(&json!({"model": "m"})).is_err());
    let base = json!({"model": "m", "prompt": "p", "workspace": "w", "data_dir": "d", "out": "o"});
    let mut tapped = base.clone();
    tapped["ollama_port"] = json!(50123);
    tapped["approvals"] = json!("owner");
    let s = Spec::from_json(&tapped).unwrap();
    assert_eq!(s.approvals, Approvals::Owner);
    assert_eq!(s.ollama_addr(), SocketAddr::from(([127, 0, 0, 1], 50123)));
    for bad in [json!(0), json!(70000), json!("127.0.0.2:80")] {
        let mut v = base.clone();
        v["ollama_port"] = bad;
        assert!(Spec::from_json(&v).is_err());
    }
}

#[test]
fn a_reply_ollama_could_not_parse_counts_as_a_format_error() {
    for error in [
        "error parsing tool call: unexpected end",
        "XML syntax error on line 24: element <function> closed by </parameter>",
    ] {
        let report = report_of(&json!({"error": error, "request": {"rounds": []}}));
        assert_eq!(report["format_errors"], 1, "{error}");
        assert_eq!(report["format_error_kinds"]["unparsed_tool_call"], 1);
    }
    let report = report_of(&json!({"error": "model not found", "request": {"rounds": []}}));
    assert_eq!(report["format_errors"], 0);
}
