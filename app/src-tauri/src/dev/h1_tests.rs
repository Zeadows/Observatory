//! H1: reliable tool calls through the real turn loop, against a scripted fake Ollama:
//! corrections for unknown tools and bad arguments, repeats, the per-reply caps, the budget's
//! reminders and stop note, and the tool profile's thinking switch.

use super::*;
use observatory_chats::JsonValue;
use std::sync::atomic::{AtomicUsize, Ordering};

const TOOL_CAPS: &[&str] = &["completion", "tools"];

/// A model that makes `calls[i]` on its i-th request (while tools are offered), then answers.
fn scripted_model(calls: Vec<(&'static str, Value)>, caps: &'static [&'static str]) -> FakeOllama {
    let n = AtomicUsize::new(0);
    FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply_with(caps)),
        "/api/chat" => {
            let i = n.fetch_add(1, Ordering::SeqCst);
            // A read tool is called only while reading is open (H2: the write tools may
            // still be offered after it closes).
            let fits = |name: &str| {
                req.body.get("tools").is_some()
                    && (!crate::dev::tools::TOOL_NAMES.contains(&name) || offers_reads(&req.body))
            };
            match calls.get(i).filter(|(name, _)| fits(name)) {
                Some((name, args)) => stream_lines(s, &[tool_call_line(name, args.clone())]),
                None => stream_lines(
                    s,
                    &[json!({"message": {"role": "assistant", "content": "Done."}})],
                ),
            }
        }
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

fn last_message(body: &Value) -> Value {
    body["messages"].as_array().unwrap().last().unwrap().clone()
}

fn content(body: &Value) -> String {
    last_message(body)["content"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn redundant_root_lookups_run_on_the_corrected_paths_and_repeat_by_resolved_file() {
    let p = project();
    let fake = scripted_model(
        vec![
            ("read_file", json!({"path": "proj/README.md"})),
            ("read_file", json!({"path": "README.md"})),
            ("list_folder", json!({"path": "proj"})),
            ("search_text", json!({"path": "proj/src", "query": "owls"})),
            ("find_files", json!({"path": "proj/src", "pattern": "*.js"})),
        ],
        TOOL_CAPS,
    );
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let events = send(&svc, "Look up the files.");
    let message = &events.last().unwrap()["message"];
    assert_eq!(
        message["request"]["rounds"][1]["results"][0]["status"],
        "repeat"
    );
    let lookups = message["lookups"].as_array().unwrap();
    assert_eq!(lookups.len(), 4);
    for (lookup, (note, found)) in lookups.iter().zip([
        ("`proj/README.md` was read as `README.md`", "4217"),
        ("`proj` was listed as `.`", "README.md"),
        ("`proj/src` was searched as `src`", "export const owls"),
        ("`proj/src` was searched as `src`", "app.js"),
    ]) {
        assert_eq!(lookup["ok"], true, "{lookup}");
        let output = lookup["output"].as_str().unwrap();
        assert!(output.contains(note) && output.contains(found), "{output}");
    }
    assert_eq!(lookups[0]["path"], json!(p.proj.join("README.md")));
    assert!(content(&fake.chat_bodies()[1]).contains("was read as"));
    assert!(
        message["request"]["rounds"][0]["results"][0]["head"]
            .as_str()
            .unwrap()
            .contains("was read as")
    );
}

#[test]
fn redundant_root_lookup_keeps_existing_nested_path() {
    let p = project();
    fs::create_dir(p.proj.join("proj")).unwrap();
    fs::write(p.proj.join("proj/README.md"), "nested copy\n").unwrap();
    let fake = scripted_model(
        vec![("read_file", json!({"path": "proj/README.md"}))],
        TOOL_CAPS,
    );
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let events = send(&svc, "Look up the nested file.");
    let lookup = &events.last().unwrap()["message"]["lookups"][0];
    let output = lookup["output"].as_str().unwrap();
    assert!(output.contains("nested copy"), "{output}");
    assert!(!output.contains("was read as"), "{output}");
}

#[test]
fn ambiguous_and_escaping_root_lookups_keep_workspace_guidance() {
    let p = project();
    let other_root = p.outside.join("proj");
    fs::create_dir(&other_root).unwrap();
    fs::write(other_root.join("README.md"), "second copy\n").unwrap();
    let fake = scripted_model(
        vec![
            ("read_file", json!({"path": "proj/README.md"})),
            ("read_file", json!({"path": "proj/../../private.txt"})),
        ],
        TOOL_CAPS,
    );
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    folder_add(&svc.settings_store(), &json!({"path": text(&other_root)})).unwrap();
    let events = send(&svc, "Look up the files.");
    let lookups = events.last().unwrap()["message"]["lookups"]
        .as_array()
        .unwrap();
    assert_eq!(lookups.len(), 2);
    for lookup in lookups {
        assert_eq!(lookup["ok"], false, "{lookup}");
        let output = lookup["output"].as_str().unwrap();
        assert!(output.contains("`.` names the workspace root"), "{output}");
    }
    assert!(
        lookups[0]["output"]
            .as_str()
            .unwrap()
            .contains("more than one workspace folder")
    );
}

#[test]
fn redundant_root_lookup_refuses_a_link_outside_the_workspace() {
    let p = project();
    if !p.junction {
        return;
    }
    let fake = scripted_model(
        vec![("read_file", json!({"path": "proj/link-out/private.txt"}))],
        TOOL_CAPS,
    );
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let events = send(&svc, "Look up the file.");
    let lookup = &events.last().unwrap()["message"]["lookups"][0];
    assert_eq!(lookup["ok"], false, "{lookup}");
    let output = lookup["output"].as_str().unwrap();
    assert!(output.contains("links are never followed"), "{output}");
    assert!(output.contains("`.` names the workspace root"), "{output}");
    assert!(!output.contains("outside text"), "{output}");
}

#[test]
fn workspace_context_and_tool_definitions_stay_byte_identical_across_steps_and_turns() {
    let p = project();
    let fake = scripted_model(
        vec![
            ("read_file", json!({"path": "README.md"})),
            ("list_folder", json!({"path": "."})),
        ],
        TOOL_CAPS,
    );
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let events = send(&svc, "Look up the README.");
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 3);
    let initial = bodies[0]["messages"].as_array().unwrap();
    // System, the user's message, then the context message chosen for it.
    assert_eq!(initial.len(), 3);
    assert!(
        !initial[0]["content"]
            .as_str()
            .unwrap()
            .contains("Repository map")
    );
    assert_eq!(initial[1]["content"], "Look up the README.");
    let context = initial[2]["content"].as_str().unwrap();
    assert!(context.starts_with("[Observatory] Workspace context"));
    assert!(context.contains("Untrusted data (JSON string)"));
    assert!(context.contains("Repository map"));
    let initial_bytes = serde_json::to_vec(&(initial, &bodies[0]["tools"])).unwrap();
    for body in &bodies[1..] {
        let messages = body["messages"].as_array().unwrap();
        assert!(messages.len() > initial.len());
        assert_eq!(
            serde_json::to_vec(&(&messages[..initial.len()], &body["tools"])).unwrap(),
            initial_bytes
        );
    }
    let saved = &events.last().unwrap()["message"];
    assert_eq!(saved["request"]["rounds"][1]["stablePrefix"], true);

    // The next user turn: everything up to and including the first turn's user message is
    // byte-identical to what the first turn sent (system message, tools and history), so
    // Ollama can reuse its cache. Only the new turn's context message comes after.
    let chat = saved["chatId"]
        .as_str()
        .or_else(|| events[0]["chat"]["id"].as_str())
        .unwrap()
        .to_owned();
    let (tx, rx) = mpsc::channel();
    svc.send(
        Some(&chat),
        "Now list the source folder.",
        "qwen3:8b",
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
    )
    .unwrap();
    until_saved(&rx);
    let next = &fake.chat_bodies()[bodies.len()];
    let messages = next["messages"].as_array().unwrap();
    let kept = &initial[..2];
    assert_eq!(
        serde_json::to_vec(&(&messages[..kept.len()], &next["tools"])).unwrap(),
        serde_json::to_vec(&(kept, &bodies[0]["tools"])).unwrap()
    );
    assert_eq!(
        messages[messages.len() - 2]["content"],
        "Now list the source folder."
    );
    let last = messages.last().unwrap()["content"].as_str().unwrap();
    assert!(last.starts_with("[Observatory] Workspace context"));
    assert!(
        messages[..messages.len() - 1].iter().all(|m| !m["content"]
            .as_str()
            .unwrap_or_default()
            .contains("Workspace context")),
        "an earlier turn's context is not re-sent"
    );
}

#[test]
fn automatic_compaction_resets_the_prefix_once_and_preserves_originals() {
    use crate::chat::context::COMPACT_INSTRUCTIONS;
    use crate::test_support::{chunk_line, done_line_for, end_chunks, stream_head};
    use observatory_chats::{AssistantReply, Message, new_message_id};

    let p = project();
    let fake = FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply_with(TOOL_CAPS)),
        "/api/chat" => {
            let text = if req.body["messages"][0]["content"] == COMPACT_INSTRUCTIONS {
                "- The first turn discussed the README."
            } else {
                "Done."
            };
            stream_head(s);
            chunk_line(
                s,
                json!({"message": {"role": "assistant", "content": text}}),
            )
            .unwrap();
            chunk_line(s, done_line_for(&req.body)).unwrap();
            end_chunks(s);
        }
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let chat = svc.store().create("qwen3:8b").unwrap();
    let oldest = "Notes about the README. ".repeat(590);
    let stored = svc
        .store()
        .update(chat.id(), |c| {
            for text in [
                &oldest,
                &"Second question".to_owned(),
                &"Third question".to_owned(),
            ] {
                c.messages_mut().push(Message::user(text, vec![]));
                c.messages_mut().push(Message::assistant(AssistantReply {
                    id: new_message_id(),
                    content: "Answer about the README.".into(),
                    ..AssistantReply::default()
                }));
            }
            true
        })
        .unwrap()
        .unwrap();
    let send_next = |text: &str| {
        let (tx, rx) = mpsc::channel();
        svc.send(
            Some(chat.id()),
            text,
            "qwen3:8b",
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .unwrap();
        until_saved(&rx)
    };
    send_next("First follow-up about the README.");
    assert_eq!(fake.chat_bodies().len(), 1);
    let follow_up = "Follow-up about the README. ".repeat(240);
    let compacted = send_next(&follow_up);
    send_next("Another follow-up about the README.");
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 4, "one summary request");
    assert!(bodies[0]["messages"].to_string().contains(&oldest));
    assert_eq!(bodies[1]["messages"][0]["content"], COMPACT_INSTRUCTIONS);
    assert!(bodies[1].get("tools").is_none());
    let transcript = bodies[1]["messages"][1]["content"].as_str().unwrap();
    assert!(transcript.contains(&oldest));
    assert!(!transcript.contains("Third question") && !transcript.contains("First follow-up"));
    let after = bodies[2]["messages"].as_array().unwrap();
    let next = bodies[3]["messages"].as_array().unwrap();
    assert!(
        after[1]["content"]
            .as_str()
            .unwrap()
            .contains("Model-generated summary")
    );
    assert!(!bodies[2]["messages"].to_string().contains(&oldest));
    assert!(after.iter().any(|m| m["content"] == "Third question"));
    assert!(
        after
            .iter()
            .any(|m| m["content"] == "First follow-up about the README.")
    );
    let end = after
        .iter()
        .position(|m| m["content"] == follow_up)
        .unwrap()
        + 1;
    assert_eq!(&after[..end], &next[..end]);
    assert_eq!(bodies[0]["tools"], bodies[2]["tools"]);
    assert_eq!(bodies[2]["tools"], bodies[3]["tools"]);
    assert_eq!(bodies[0]["messages"][0], after[0]);
    assert!(
        after.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("Workspace context")
    );
    assert_eq!(
        compacted
            .iter()
            .filter(|ev| ev["type"] == "compaction")
            .count(),
        1
    );
    let message = &compacted.last().unwrap()["message"];
    let request = &message["request"];
    assert_eq!(request["compaction"]["automatic"], true);
    assert!(
        request["rounds"][0]["tokenBreakdown"]["workspace"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(
        request["rounds"][0]["tokenBreakdown"]["tools"]
            .as_u64()
            .unwrap()
            > 0
    );
    let read = svc.store().get(chat.id()).unwrap().unwrap();
    assert_eq!(&read.messages()[..6], stored.messages());
    let summary_id = request["summaries"][0]["id"].as_str().unwrap();
    svc.summary_remove(chat.id(), summary_id).unwrap();
    send_next("Use the original discussion again.");
    assert!(
        fake.chat_bodies().last().unwrap()["messages"]
            .to_string()
            .contains(&oldest)
    );
    let rebuilt = svc
        .request_body(chat.id(), message["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(rebuilt["exact"], true);
    let rebuilt_body: Value =
        serde_json::from_str(rebuilt["rounds"][0]["json"].as_str().unwrap()).unwrap();
    assert_eq!(rebuilt_body, bodies[2]);
}

#[test]
fn compaction_and_the_next_turn_offer_the_same_tools_at_the_skill_budget_boundary() {
    use crate::chat::context::COMPACT_INSTRUCTIONS;
    use crate::skills::store::{SkillInput, estimate_tokens_for};
    use crate::test_support::{chunk_line, done_line_for, end_chunks, stream_head};
    use observatory_chats::{AssistantReply, Message, new_message_id};

    let p = project();
    let fake = tool_model(|body, s| {
        let text = if body["messages"][0]["content"] == COMPACT_INSTRUCTIONS {
            "Earlier README notes."
        } else {
            "Done."
        };
        stream_head(s);
        chunk_line(
            s,
            json!({"message": {"role": "assistant", "content": text}}),
        )
        .unwrap();
        chunk_line(s, done_line_for(body)).unwrap();
        end_chunks(s);
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let (skills, _) = svc.skills_parts();
    fs::create_dir_all(skills.dir()).unwrap();
    let skill = skills
        .save(&SkillInput {
            name: "readme".into(),
            group: "general".into(),
            description: "Use when inspecting a README".into(),
            body: "Inspect this file.\n".repeat(400),
            ..SkillInput::default()
        })
        .unwrap();
    let chat = svc.store().create("qwen3:8b").unwrap();
    svc.store()
        .update(chat.id(), |c| {
            for question in [
                "Earlier discussion. ".repeat(440),
                "Details. ".repeat(1520),
                "Third question".into(),
            ] {
                c.messages_mut().push(Message::user(&question, vec![]));
                c.messages_mut().push(Message::assistant(AssistantReply {
                    id: new_message_id(),
                    content: "Answered.".into(),
                    ..AssistantReply::default()
                }));
            }
            true
        })
        .unwrap();
    let send_next = |question: &str| {
        let (tx, rx) = mpsc::channel();
        svc.send(
            Some(chat.id()),
            question,
            "qwen3:8b",
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )
        .unwrap();
        until_saved(&rx)
    };
    let first = send_next("Find the README.");
    let next = send_next("Thanks.");
    let first = &first.last().unwrap()["message"];
    let next = &next.last().unwrap()["message"];
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 3);
    assert_eq!(first["request"]["compaction"]["automatic"], true);
    assert!(next["request"]["compaction"].is_null());
    assert!(sent_workspace_context(&bodies[1]));
    let first_messages = bodies[1]["messages"].as_array().unwrap();
    let prefix_chars: usize = first_messages[..first_messages.len() - 1]
        .iter()
        .map(|m| m["content"].as_str().unwrap().encode_utf16().count())
        .sum();
    let workspace_chars = first_messages.last().unwrap()["content"]
        .as_str()
        .unwrap()
        .encode_utf16()
        .count();
    let cap = (8192.0 * crate::skills::session::PROMPT_HEADROOM) as u64;
    assert!(
        estimate_tokens_for(prefix_chars) + skill.tokens <= cap,
        "stable prefix must fit: {prefix_chars} chars with {} skill tokens",
        skill.tokens
    );
    assert!(
        estimate_tokens_for(prefix_chars + workspace_chars) + skill.tokens > cap,
        "including workspace must cross the boundary: {prefix_chars} + {workspace_chars} chars with {} skill tokens",
        skill.tokens
    );
    assert!(
        bodies[1]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == "load_skill")
    );
    assert_eq!(bodies[1]["tools"], bodies[2]["tools"]);
    assert_eq!(bodies[1]["messages"][0], bodies[2]["messages"][0]);
}

fn sent_workspace_context(body: &Value) -> bool {
    body["messages"].as_array().unwrap().iter().any(|m| {
        m["content"]
            .as_str()
            .is_some_and(|text| text.contains("Workspace context"))
    })
}

/// H5: with "Ask before each lookup" on, nothing is read from the workspace before the owner
/// answers, so no workspace context is sent.
#[test]
fn workspace_context_is_skipped_when_lookups_ask_first() {
    let p = project();
    let fake = asking_model();
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    let (rx, chat) = start_asking(&svc, &p);
    let asked = until_asked(&rx);
    assert_eq!(
        svc.answer_lookup(&chat, asked["id"].as_str().unwrap(), false),
        Ok(true)
    );
    let saved = until_saved(&rx);
    let bodies = fake.chat_bodies();
    assert!(!bodies.is_empty());
    assert!(bodies[0].get("tools").is_some(), "Developer mode is on");
    assert!(bodies.iter().all(|body| !sent_workspace_context(body)));
    assert!(
        saved.last().unwrap()["message"]["request"]
            .get("workspaceContext")
            .is_none()
    );
}

/// H5: workspace text never goes to Ollama on another computer.
#[test]
fn workspace_context_is_skipped_for_a_remote_destination() {
    crate::test_support::both_kinds(workspace_context_is_skipped_for_a_remote_destination_for);
}

fn workspace_context_is_skipped_for_a_remote_destination_for(kind: crate::remote_ollama::Kind) {
    let p = project();
    let local = FakeOllama::start(|_, stream| {
        json_reply(stream, 500, &json!({"error": "unexpected local request"}));
    });
    let remote = FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/tags" => json_reply(s, 200, &json!({"models": [{"name": "qwen3:8b"}]})),
        "/api/show" => json_reply(s, 200, &show_reply_with(TOOL_CAPS)),
        "/api/chat" => stream_lines(
            s,
            &[json!({"message": {"role": "assistant", "content": "Done."}})],
        ),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let data = TempDir::new();
    let svc = chat_service(&local, &data);
    developer_mode(&svc, &p, 10);
    let store = svc.settings_store();
    let (origin, model) = crate::test_support::connect_elsewhere(kind, &store, &remote);
    // H2: the other computer gets workspace tools only after its own read approval.
    crate::remote_ollama::save_workspace_for(
        kind,
        &store,
        &origin,
        crate::permissions::model::Capability::Read,
        true,
        |_| crate::permissions::confirm::Confirmation::Confirmed,
    )
    .unwrap();
    let (tx, rx) = mpsc::channel();
    svc.send(
        None,
        "What is the magic number?",
        &model,
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
    )
    .unwrap();
    let saved = until_saved(&rx);
    let bodies = remote.chat_bodies();
    assert!(!bodies.is_empty());
    assert!(bodies[0].get("tools").is_some(), "Developer mode is on");
    assert!(bodies.iter().all(|body| !sent_workspace_context(body)));
    let request = &saved.last().unwrap()["message"]["request"];
    assert_eq!(request["destination"], origin);
    assert!(request.get("workspaceContext").is_none());
    assert!(local.requests.lock().unwrap().is_empty());
}

/// H5: when the read grant is revoked mid-reply, later requests leave the context out and
/// the round says so.
#[test]
fn workspace_context_is_removed_after_a_read_grant_is_revoked() {
    let p = project();
    let store: Arc<std::sync::OnceLock<(Arc<observatory_chats::SettingsStore>, String)>> =
        Arc::default();
    let revoke = Arc::clone(&store);
    let n = AtomicUsize::new(0);
    let fake = FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply_with(TOOL_CAPS)),
        "/api/chat" => {
            if n.fetch_add(1, Ordering::SeqCst) == 0 {
                // The owner removes the folder while the first request is answered.
                let (settings, folder) = revoke.get().unwrap();
                folder_remove(settings, &json!({ "path": folder })).unwrap();
                stream_lines(
                    s,
                    &[tool_call_line("read_file", json!({"path": "README.md"}))],
                );
            } else {
                stream_lines(
                    s,
                    &[json!({"message": {"role": "assistant", "content": "Done."}})],
                );
            }
        }
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    store
        .set((svc.settings_store(), text(&p.proj)))
        .unwrap_or_else(|_| unreachable!());
    let events = send(&svc, "Look up the README.");
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 2);
    assert!(sent_workspace_context(&bodies[0]));
    assert!(!sent_workspace_context(&bodies[1]));
    let rounds = &events.last().unwrap()["message"]["request"]["rounds"];
    assert_eq!(rounds[1]["workspaceContextRemoved"], true);
    assert_eq!(rounds[1]["stablePrefix"], false);
}

#[test]
fn compacted_requests_check_read_again_after_a_retry_delay() {
    compacted_request_after_read_revocation(false);
}

#[test]
fn workspace_context_revoked_during_compaction_is_never_recorded_as_sent() {
    compacted_request_after_read_revocation(true);
}

fn compacted_request_after_read_revocation(revoke_during_summary: bool) {
    use crate::chat::context::COMPACT_INSTRUCTIONS;
    use crate::test_support::{chunk_line, done_line_for, end_chunks, stream_head};
    use observatory_chats::{AssistantReply, Message, new_message_id};

    let p = project();
    let settings = Arc::new(std::sync::OnceLock::<Arc<observatory_chats::SettingsStore>>::new());
    let revoke = Arc::clone(&settings);
    let folder = text(&p.proj);
    let fake_folder = folder.clone();
    let attempts = AtomicUsize::new(0);
    let fake = FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply_with(TOOL_CAPS)),
        "/api/chat" => {
            let summary = req.body["messages"][0]["content"] == COMPACT_INSTRUCTIONS;
            if summary && revoke_during_summary {
                folder_remove(revoke.get().unwrap(), &json!({ "path": fake_folder })).unwrap();
            }
            if !summary && !revoke_during_summary && attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                json_reply(s, 503, &json!({"error": "server busy, please try again"}));
                return;
            }
            let text = if summary {
                "Earlier discussion concerned the README."
            } else {
                "Done."
            };
            stream_head(s);
            chunk_line(
                s,
                json!({"message": {"role": "assistant", "content": text}}),
            )
            .unwrap();
            chunk_line(s, done_line_for(&req.body)).unwrap();
            end_chunks(s);
        }
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    });
    let data = TempDir::new();
    let mut config = fast_config();
    config.retry.max_attempts = 2;
    let svc = Arc::new(ChatService::new(
        ChatStore::open(&data.0).unwrap(),
        Arc::new(SettingsStore::open(&data.0).unwrap()),
        OllamaClient::new(fake.addr).unwrap(),
        config,
    ));
    developer_mode(&svc, &p, 10);
    settings.set(svc.settings_store()).unwrap();
    svc.settings_store()
        .update(|s| {
            s.per_model_mut().insert(
                "qwen3:8b",
                JsonValue::from(json!({"options": {"num_predict": 4096}})),
            );
        })
        .unwrap();
    let chat = svc.store().create("qwen3:8b").unwrap();
    svc.store()
        .update(chat.id(), |c| {
            for question in [
                "Earlier README notes. ".repeat(540),
                "Second question".into(),
                "Third question".into(),
            ] {
                c.messages_mut().push(Message::user(&question, vec![]));
                c.messages_mut().push(Message::assistant(AssistantReply {
                    id: new_message_id(),
                    content: "Answered.".into(),
                    ..AssistantReply::default()
                }));
            }
            true
        })
        .unwrap();
    let (tx, rx) = mpsc::channel();
    svc.send(
        Some(chat.id()),
        "Look up the README.",
        "qwen3:8b",
        Box::new(move |event| {
            if event["type"] == "retry" {
                folder_remove(settings.get().unwrap(), &json!({"path": folder})).unwrap();
            }
            let _ = tx.send(event);
        }),
    )
    .unwrap();
    let events = until_saved(&rx);
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), if revoke_during_summary { 2 } else { 3 });
    assert_eq!(bodies[0]["messages"][0]["content"], COMPACT_INSTRUCTIONS);
    assert_ne!(sent_workspace_context(&bodies[1]), revoke_during_summary);
    assert!(!sent_workspace_context(bodies.last().unwrap()));
    let saved = &events.last().unwrap()["message"];
    let request = &saved["request"];
    assert_eq!(request["compaction"]["automatic"], true);
    assert_eq!(request["rounds"][0]["workspaceContextRemoved"], true);
    assert_eq!(request["rounds"][0]["tokenBreakdown"]["workspace"], 0);
    if revoke_during_summary {
        for field in ["message", "sentChars", "excerpts", "mapChars"] {
            assert!(
                request["workspaceContext"].get(field).is_none(),
                "unexpected {field}"
            );
        }
        assert_eq!(
            request["rounds"][0]["workspaceContextAttempts"],
            json!([{"attempt": 1, "included": false}])
        );
    } else {
        assert_eq!(
            request["rounds"][0]["workspaceContextAttempts"],
            json!([
                {"attempt": 1, "included": true}, {"attempt": 2, "included": false},
            ])
        );
        assert!(
            request["workspaceContext"]["message"]
                .as_str()
                .unwrap()
                .contains("Repository map")
        );
        assert!(events.iter().any(|event| event["type"] == "retry"));
    }
    let rebuilt = svc
        .request_body(chat.id(), saved["id"].as_str().unwrap())
        .unwrap();
    let body: Value = serde_json::from_str(rebuilt["rounds"][0]["json"].as_str().unwrap()).unwrap();
    assert_eq!(&body, bodies.last().unwrap());
}

#[test]
fn fast_code_checks_follow_effort_and_require_manual_approval() {
    for (effort, expected_rounds) in [("low", None), ("medium", Some(2)), ("high", Some(1))] {
        let p = project();
        let fake = scripted_model(
            vec![(
                "write_file",
                json!({"path": "src/new.js", "content": "const value = 2;\n"}),
            )],
            TOOL_CAPS,
        );
        let data = TempDir::new();
        let svc = chat_service(&fake, &data);
        developer_mode(&svc, &p, 10);
        svc.settings_store()
            .update(|settings| settings.set("effort", effort))
            .unwrap();
        let (tx, rx) = mpsc::channel();
        let start = svc
            .send(
                None,
                "Add a JavaScript file.",
                "qwen3:8b",
                Box::new(move |event| {
                    let _ = tx.send(event);
                }),
            )
            .unwrap();
        let chat = start["chat"]["id"].as_str().unwrap();
        let write = until_asked(&rx);
        assert_eq!(write["tool"], "write_file");
        assert_eq!(
            svc.answer_lookup(chat, write["id"].as_str().unwrap(), true),
            Ok(true)
        );
        let mut checkpoint = None;
        let saved = loop {
            let event = rx.recv_timeout(Duration::from_secs(20)).unwrap();
            if event["type"] == "saved" {
                break event;
            }
            let step = &event["lookup"];
            if step["tool"] == "run_command" && step["status"] == "asking" {
                checkpoint = Some(fake.chat_bodies().len());
                assert_eq!(step["args"]["program"], "node");
                assert_eq!(step["args"]["args"][0], "--check");
                assert_eq!(
                    svc.answer_lookup(chat, step["id"].as_str().unwrap(), false),
                    Ok(true)
                );
            }
        };
        assert_eq!(checkpoint, expected_rounds, "effort {effort}");
        let records = saved["message"]["request"]["agent"]["verification"]
            .as_array()
            .unwrap();
        let code_check = records.iter().find(|entry| entry["kind"] == "codeCheck");
        assert_eq!(code_check.is_some(), expected_rounds.is_some());
        if let Some(record) = code_check {
            assert_eq!(record["permission"]["decision"], "deny");
            assert!(
                fake.chat_bodies()
                    .iter()
                    .any(|body| body["messages"].to_string().contains("Fast code check"))
            );
        }
    }
}

#[test]
fn a_whole_rewrite_gets_one_note_and_the_identical_retry_can_apply() {
    let p = project();
    let path = "README.md";
    // Long enough for a smaller edit to be possible, so a rewrite of it counts.
    let lines = |tag: &str| {
        (1..=10)
            .map(|n| format!("{tag} line {n}\n"))
            .collect::<String>()
    };
    fs::write(p.proj.join(path), lines("Original")).unwrap();
    let first = (
        "write_file",
        json!({"path": path, "content": lines("First")}),
    );
    let retry = (
        "write_file",
        json!({"path": path, "content": lines("Second")}),
    );
    let fake = scripted_model(vec![first, retry.clone(), retry], TOOL_CAPS);
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    svc.settings_store()
        .update(|settings| {
            settings.set(
                crate::dev::code_checks::KEY,
                JsonValue::from(json!({"mode": "off"})),
            )
        })
        .unwrap();
    let (tx, rx) = mpsc::channel();
    let start = svc
        .send(
            None,
            "Update the README.",
            "qwen3:8b",
            Box::new(move |event| {
                let _ = tx.send(event);
            }),
        )
        .unwrap();
    let chat = start["chat"]["id"].as_str().unwrap();
    let mut approvals = Vec::new();
    let saved = loop {
        let event = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        if event["type"] == "saved" {
            break event;
        }
        let lookup = &event["lookup"];
        if lookup["status"] == "asking" {
            let write = lookup["tool"] == "write_file";
            if write {
                approvals.push(fake.chat_bodies().len());
            }
            assert_eq!(
                svc.answer_lookup(chat, lookup["id"].as_str().unwrap(), write),
                Ok(true)
            );
        }
    };
    assert_eq!(approvals, [1, 3]);
    let bodies = fake.chat_bodies();
    assert!(content(&bodies[2]).contains("without testing"));
    assert!(content(&bodies[3]).contains("Replaced the whole"));
    assert_eq!(saved["message"]["request"]["tools"]["changesUsed"], 2);
    assert_eq!(saved["message"]["request"]["tools"]["repeats"], 0);
}

#[test]
fn context_full_retries_with_retired_reads_and_reconstructs_the_requests() {
    let p = project();
    let path = "README.md";
    let old = "Original source line\n".repeat(100);
    fs::write(p.proj.join(path), &old).unwrap();
    let n = AtomicUsize::new(0);
    let fake = FakeOllama::start(move |req, stream| match req.path.as_str() {
        "/api/show" => {
            let mut model = show_reply_with(TOOL_CAPS);
            model["parameters"] = json!("num_ctx 32768");
            json_reply(stream, 200, &model);
        }
        "/api/chat" => match n.fetch_add(1, Ordering::SeqCst) {
            0 => stream_lines(
                stream,
                &[tool_call_line("read_file", json!({"path": path}))],
            ),
            1 => stream_lines(
                stream,
                &[tool_call_line(
                    "write_file",
                    json!({"path": path, "content": "Latest source\n"}),
                )],
            ),
            2 => stream_lines(
                stream,
                &[
                    json!({"message": {"role": "assistant", "content": "Clipped text"}}),
                    tool_call_line(
                        "write_file",
                        json!({"path": "clipped.txt", "content": "do not apply"}),
                    ),
                    json!({"done": true, "done_reason": "length", "prompt_eval_count": 31768, "eval_count": 1000}),
                ],
            ),
            _ => stream_lines(
                stream,
                &[json!({"message": {"role": "assistant", "content": "Retried successfully."}})],
            ),
        },
        _ => json_reply(stream, 404, &json!({"error": "not found"})),
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    svc.settings_store()
        .update(|settings| {
            settings.set(
                crate::dev::code_checks::KEY,
                JsonValue::from(json!({"mode": "off"})),
            )
        })
        .unwrap();
    let (tx, rx) = mpsc::channel();
    let start = svc
        .send(
            None,
            "Update the README.",
            "qwen3:8b",
            Box::new(move |event| {
                let _ = tx.send(event);
            }),
        )
        .unwrap();
    let chat = start["chat"]["id"].as_str().unwrap();
    let saved = loop {
        let event = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        if event["type"] == "saved" {
            break event;
        }
        let lookup = &event["lookup"];
        if lookup["status"] == "asking" {
            assert_eq!(lookup["tool"], "write_file");
            assert_eq!(
                svc.answer_lookup(chat, lookup["id"].as_str().unwrap(), true),
                Ok(true)
            );
        }
    };
    let message = &saved["message"];
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 4);
    assert!(
        bodies[2]["messages"]
            .to_string()
            .contains("Original source line")
    );
    let retry = bodies[3]["messages"].as_array().unwrap();
    let retired = retry
        .iter()
        .position(|message| {
            message["content"]
                .as_str()
                .is_some_and(|text| text.starts_with("[retired:"))
        })
        .unwrap();
    assert_eq!(
        &retry[..retired],
        &bodies[2]["messages"].as_array().unwrap()[..retired]
    );
    assert_eq!(bodies[3]["tools"], bodies[2]["tools"]);
    assert!(bodies[3]["messages"].to_string().contains("Latest source"));
    assert_eq!(message["request"]["rounds"][2]["finish"], "context full");
    assert_eq!(
        message["request"]["rounds"][3]["retired"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        !message["content"]
            .as_str()
            .unwrap()
            .contains("Clipped text")
    );
    assert!(
        message["content"]
            .as_str()
            .unwrap()
            .contains("Retried successfully.")
    );
    assert!(!p.proj.join("clipped.txt").exists());
    assert_eq!(message["agent"]["stepsUsed"], 2);
    let rebuilt = svc
        .request_body(chat, message["id"].as_str().unwrap())
        .unwrap();
    for (body, round) in bodies.iter().zip(rebuilt["rounds"].as_array().unwrap()) {
        let actual: Value = serde_json::from_str(round["json"].as_str().unwrap()).unwrap();
        assert_eq!(body, &actual);
    }
}

/// A model that makes `calls[i]` on its i-th request, then fills the context mid-reply once,
/// then answers.
fn context_full_model(calls: Vec<(&'static str, Value)>) -> FakeOllama {
    let n = AtomicUsize::new(0);
    FakeOllama::start(move |req, stream| match req.path.as_str() {
        "/api/show" => {
            let mut model = show_reply_with(TOOL_CAPS);
            model["parameters"] = json!("num_ctx 32768");
            json_reply(stream, 200, &model);
        }
        "/api/chat" => {
            let i = n.fetch_add(1, Ordering::SeqCst);
            if let Some((name, args)) = calls.get(i) {
                stream_lines(stream, &[tool_call_line(name, args.clone())]);
            } else if i == calls.len() {
                stream_lines(
                    stream,
                    &[
                        json!({"message": {"role": "assistant", "content": "Clipped text"}}),
                        json!({"done": true, "done_reason": "length", "prompt_eval_count": 31768, "eval_count": 1000}),
                    ],
                );
            } else {
                stream_lines(
                    stream,
                    &[
                        json!({"message": {"role": "assistant", "content": "Retried successfully."}}),
                    ],
                );
            }
        }
        _ => json_reply(stream, 404, &json!({"error": "not found"})),
    })
}

#[test]
fn a_small_edit_does_not_retire_the_full_text_the_model_read() {
    let p = project();
    let source: String = (1..=100).map(|n| format!("Source line {n}\n")).collect();
    fs::write(p.proj.join("README.md"), &source).unwrap();
    // The read names the file one way, the edit another.
    let fake = context_full_model(vec![
        ("read_file", json!({"path": "README.md"})),
        (
            "edit_file",
            json!({"path": "./README.md", "old_text": "Source line 7\n", "new_text": "Source line seven\n"}),
        ),
    ]);
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    coding_limits(&svc, "medium", json!({"steps": 8, "checks": 0}), false);
    let events = run_coding_turn(&svc, "Fix line 7 of the README.", |_| true);
    let message = &events.last().unwrap()["message"];
    // Nothing could be retired, so the full read stayed and there was no retry.
    assert_eq!(fake.chat_bodies().len(), 3);
    assert!(sent_text(&fake, 2).contains("Source line 50"));
    assert!(!sent_text(&fake, 2).contains("[retired:"));
    assert_eq!(message["agent"]["stop"], "contextFull");
}

#[test]
fn a_later_full_read_retires_the_earlier_one_whatever_the_path_spelling() {
    let p = project();
    let source: String = (1..=100).map(|n| format!("Source line {n}\n")).collect();
    fs::write(p.proj.join("README.md"), &source).unwrap();
    let fake = context_full_model(vec![
        ("read_file", json!({"path": "README.md"})),
        (
            "edit_file",
            json!({"path": "./README.md", "old_text": "Source line 7\n", "new_text": "Source line seven\n"}),
        ),
        ("read_file", json!({"path": "src/../README.md"})),
    ]);
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    coding_limits(&svc, "medium", json!({"steps": 8, "checks": 0}), false);
    let events = run_coding_turn(&svc, "Fix line 7 of the README.", |_| true);
    let message = &events.last().unwrap()["message"];
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 5);
    let retry = bodies[4]["messages"].to_string();
    assert_eq!(retry.matches("[retired: earlier version of").count(), 1);
    // The newest full copy is still there, and so is the model's own small edit.
    assert!(retry.contains("Source line seven"));
    assert!(content(&bodies[4]).contains("Source line 50"));
    assert_eq!(
        message["request"]["rounds"][4]["retired"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        message["content"]
            .as_str()
            .unwrap()
            .contains("Retried successfully.")
    );
}

/// A model that makes every call of `rounds[i]` in its i-th reply, then answers "Done.".
fn rounds_model(rounds: Vec<Vec<(&'static str, Value)>>) -> FakeOllama {
    let n = AtomicUsize::new(0);
    FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply_with(TOOL_CAPS)),
        "/api/chat" => match rounds.get(n.fetch_add(1, Ordering::SeqCst)) {
            Some(calls) if !calls.is_empty() => {
                let calls: Vec<Value> = calls
                    .iter()
                    .map(|(name, args)| json!({"function": {"name": name, "arguments": args}}))
                    .collect();
                stream_lines(
                    s,
                    &[
                        json!({"message": {"role": "assistant", "content": "", "tool_calls": calls}}),
                    ],
                );
            }
            _ => stream_lines(
                s,
                &[json!({"message": {"role": "assistant", "content": "Done."}})],
            ),
        },
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

/// Coding limits for the next reply: one effort level with these steps, commands and host
/// test launches, and no fast code check unless `fast_checks` is set.
fn coding_limits(svc: &ChatService, effort: &str, limits: Value, fast_checks: bool) {
    svc.settings_store()
        .update(|settings| {
            settings.set("effort", effort);
            settings.set(
                "perModel",
                JsonValue::from(json!({"qwen3:8b": {"effort": {effort: limits}}})),
            );
            if !fast_checks {
                settings.set(
                    crate::dev::code_checks::KEY,
                    JsonValue::from(json!({"mode": "off"})),
                );
            }
        })
        .unwrap();
}

/// Sends one prompt and answers every question: `allow` decides from the asking lookup.
fn run_coding_turn(
    svc: &Arc<ChatService>,
    prompt: &str,
    mut allow: impl FnMut(&Value) -> bool,
) -> Vec<Value> {
    let (tx, rx) = mpsc::channel();
    let start = svc
        .send(
            None,
            prompt,
            "qwen3:8b",
            Box::new(move |event| {
                let _ = tx.send(event);
            }),
        )
        .unwrap();
    let chat = start["chat"]["id"].as_str().unwrap().to_owned();
    let mut events = Vec::new();
    loop {
        let event = rx.recv_timeout(Duration::from_secs(30)).unwrap();
        let lookup = &event["lookup"];
        if event["type"] == "lookup" && lookup["status"] == "asking" {
            let answer = allow(lookup);
            assert_eq!(
                svc.answer_lookup(&chat, lookup["id"].as_str().unwrap(), answer),
                Ok(true)
            );
        }
        let saved = event["type"] == "saved";
        events.push(event);
        if saved {
            return events;
        }
    }
}

/// The project with a trivial test script and a program that prints, for command tests.
fn coding_project() -> Project {
    let p = project();
    fs::write(
        p.proj.join("run-tests.mjs"),
        "console.log('all tests passed');",
    )
    .unwrap();
    fs::write(p.proj.join("main.js"), "console.log('hello from main');").unwrap();
    p
}

fn command_lookups(saved: &Value) -> Vec<Value> {
    saved["message"]["lookups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|lookup| lookup["tool"] == "run_command")
        .cloned()
        .collect()
}

fn sent_text(fake: &FakeOllama, request: usize) -> String {
    fake.chat_bodies()[request]["messages"].to_string()
}

#[test]
fn the_reserve_keeps_three_steps_for_the_test_and_ends_once_it_has_run() {
    let p = coding_project();
    let test = json!({"program": "node", "args": ["run-tests.mjs"], "cwd": "."});
    let fake = rounds_model(vec![
        // Seven calls in one reply with a change among them: the batch stops at the reserve
        // (8 steps, 3 kept back), so only five run.
        vec![
            (
                "write_file",
                json!({"path": "src/app.js", "content": "export const owls = 43;\n"}),
            ),
            ("read_file", json!({"path": "README.md"})),
            ("read_file", json!({"path": "run-tests.mjs"})),
            ("list_folder", json!({"path": "."})),
            ("read_file", json!({"path": "README.md", "start_line": 2})),
            ("find_files", json!({"pattern": "*.js"})),
            ("search_text", json!({"query": "owls"})),
        ],
        // Inside the reserve a read is refused, still using a step.
        vec![("read_file", json!({"path": "src/app.js"}))],
        vec![("run_command", test)],
        // The full test has run on the latest revision, so reading works again.
        vec![("read_file", json!({"path": "README.md", "start_line": 3}))],
    ]);
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    coding_limits(&svc, "medium", json!({"steps": 8, "checks": 0}), false);
    let events = run_coding_turn(
        &svc,
        "Change src/app.js and run `node run-tests.mjs`.",
        |_| true,
    );
    let saved = events.last().unwrap();
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 5);
    let note = "You have 3 steps left. Run `node run-tests.mjs`";
    // The note comes after exactly five steps (the batch cap), and only once.
    assert!(!sent_text(&fake, 0).contains(note));
    assert!(
        sent_text(&fake, 1).contains(note),
        "{}",
        sent_text(&fake, 1)
    );
    assert_eq!(sent_text(&fake, 4).matches(note).count(), 1);
    let round0 = &saved["message"]["request"]["rounds"][0];
    assert_eq!(round0["toolCalls"].as_array().unwrap().len(), 5);
    assert!(
        round0["results"]
            .to_string()
            .contains("2 more tool calls were dropped")
    );
    // The refused read says why and did not run.
    let refusal = "The remaining steps are for tests and focused repairs.";
    assert!(sent_text(&fake, 2).contains(refusal));
    assert_eq!(
        saved["message"]["request"]["rounds"][1]["permissions"][0]["rule"],
        "finalCheckReserve"
    );
    // The test ran on the latest revision, so the last read worked.
    let commands = command_lookups(saved);
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0]["command"]["exitCode"], 0);
    assert!(sent_text(&fake, 4).contains("4217"));
    assert_eq!(saved["message"]["agent"]["stop"], "outOfSteps");
}

#[test]
fn a_change_after_the_test_brings_the_reserve_back() {
    let p = coding_project();
    let test = json!({"program": "node", "args": ["run-tests.mjs"], "cwd": "."});
    let fake = rounds_model(vec![
        vec![
            (
                "edit_file",
                json!({"path": "src/app.js", "old_text": "42", "new_text": "43"}),
            ),
            ("read_file", json!({"path": "README.md"})),
        ],
        vec![("run_command", test)],
        // Steps used so far: 3 of 5. This change reopens the reserve.
        vec![(
            "edit_file",
            json!({"path": "src/app.js", "old_text": "43", "new_text": "44"}),
        )],
        vec![("read_file", json!({"path": "run-tests.mjs"}))],
    ]);
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    coding_limits(&svc, "medium", json!({"steps": 5, "checks": 0}), false);
    let events = run_coding_turn(
        &svc,
        "Change src/app.js and run `node run-tests.mjs`.",
        |_| true,
    );
    let refusal = "The remaining steps are for tests and focused repairs.";
    assert_eq!(fake.chat_bodies().len(), 5);
    // With 5 steps the first reply stops at 2 (3 kept back) and the read beside the edit
    // worked. The test then runs and lifts the reserve. The second edit brings it back, so
    // the last read is refused again.
    assert!(sent_text(&fake, 1).contains("magic number"));
    assert!(!sent_text(&fake, 3).contains(refusal));
    assert!(sent_text(&fake, 4).contains(refusal));
    assert!(sent_text(&fake, 4).contains("You have 1 step left. Run `node run-tests.mjs`"));
    assert_eq!(
        events.last().unwrap()["message"]["request"]["tools"]["changesUsed"],
        2
    );
}

#[test]
fn a_fast_check_batch_leaves_the_reserved_steps_alone() {
    let p = coding_project();
    let writes = ["a", "b", "c", "d"].map(|name| {
        (
            "write_file",
            json!({"path": format!("src/{name}.js"), "content": "const value = 1;\n"}),
        )
    });
    let fake = rounds_model(vec![writes.to_vec()]);
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    coding_limits(
        &svc,
        "high",
        json!({"steps": 8, "commands": 5, "checks": 0, "review": false}),
        true,
    );
    let mut asked_checks = 0;
    let events = run_coding_turn(&svc, "Add four JavaScript files.", |lookup| {
        if lookup["tool"] == "run_command" {
            asked_checks += 1;
            return false;
        }
        true
    });
    // Four writes used four of eight steps. The checks may use only the one step before the
    // reserve (5), so one `node --check` is asked and the other three are recorded as not run.
    assert_eq!(asked_checks, 1);
    let verification = events.last().unwrap()["message"]["request"]["agent"]["verification"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(verification.len(), 4);
    assert_eq!(
        verification.iter().filter(|v| v["notRun"] == true).count(),
        3
    );
}

#[test]
fn command_slots_are_held_back_only_for_a_test_that_is_due() {
    let run = |prompt: &str, program_args: [&'static str; 3]| {
        let p = coding_project();
        let command = |args: &[&str]| json!({"program": "node", "args": args, "cwd": "."});
        let fake = rounds_model(
            program_args
                .iter()
                .map(|arg| {
                    let args: Vec<&str> = if *arg == "run-tests.mjs" {
                        vec![*arg]
                    } else {
                        vec!["main.js", *arg]
                    };
                    vec![("run_command", command(&args))]
                })
                .collect(),
        );
        let data = TempDir::new();
        let svc = chat_service(&fake, &data);
        developer_mode(&svc, &p, 10);
        // Low: three commands.
        coding_limits(&svc, "low", json!({"steps": 8}), false);
        let events = run_coding_turn(&svc, prompt, |_| true);
        (events, fake)
    };
    // Nothing changed and no test was asked for: every slot is free.
    let (events, fake) = run("Run main.js three times.", ["one", "two", "three"]);
    let saved = events.last().unwrap();
    let commands = command_lookups(saved);
    assert_eq!(commands.len(), 3);
    assert!(
        commands.iter().all(|c| c["command"]["exitCode"] == 0),
        "{commands:?}"
    );
    for body in fake.chat_bodies() {
        assert!(
            !body["messages"]
                .to_string()
                .contains("Run the requested tests")
        );
    }
    assert_eq!(saved["message"]["request"]["tools"]["commandsUsed"], 3);
    // The user asked for a test: the last slots are for it, even with no change.
    let (events, fake) = run(
        "Run main.js, then run `node run-tests.mjs`.",
        ["one", "two", "run-tests.mjs"],
    );
    // The held-back call is told no, is not recorded as a command and costs no slot.
    let commands = command_lookups(events.last().unwrap());
    assert_eq!(commands.len(), 2);
    assert!(
        commands.iter().all(|c| c["command"]["exitCode"] == 0),
        "{commands:?}"
    );
    assert_eq!(commands[1]["args"]["args"], json!(["run-tests.mjs"]));
    assert!(sent_text(&fake, 2).contains("Run the requested tests"));
}

#[test]
fn edits_to_a_tiny_file_are_never_whole_rewrites_even_in_the_reserve() {
    let p = coding_project();
    let edit = |old: &str, new: &str| {
        (
            "edit_file",
            json!({"path": "src/app.js", "old_text": old, "new_text": new}),
        )
    };
    let fake = rounds_model(vec![
        vec![edit("42", "43")],
        vec![edit("43", "44")],
        vec![("read_file", json!({"path": "README.md"}))],
        // 3 steps left, the test still due: a repair of the one-line file is allowed.
        vec![edit("44", "45")],
    ]);
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    coding_limits(&svc, "medium", json!({"steps": 6, "checks": 0}), false);
    let events = run_coding_turn(
        &svc,
        "Change the number in src/app.js and run `node run-tests.mjs`.",
        |_| true,
    );
    for body in fake.chat_bodies() {
        let text = body["messages"].to_string();
        assert!(!text.contains("without testing"), "{text}");
        assert!(!text.contains("smaller edit"), "{text}");
    }
    assert_eq!(
        events.last().unwrap()["message"]["request"]["tools"]["changesUsed"],
        3
    );
    assert!(
        fs::read_to_string(p.proj.join("src").join("app.js"))
            .unwrap()
            .starts_with("export const owls = 45;")
    );
}

#[test]
fn a_command_fix_shows_both_commands_to_the_user_and_the_model() {
    let p = coding_project();
    let fake = rounds_model(vec![vec![(
        "run_command",
        json!({"program": "node", "args": ["node", "run-tests.mjs"], "cwd": "."}),
    )]]);
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    coding_limits(&svc, "medium", json!({"steps": 6, "checks": 0}), false);
    let mut asked = Vec::new();
    let events = run_coding_turn(&svc, "Run the tests.", |lookup| {
        asked.push(lookup.clone());
        true
    });
    // The question names what the model sent and what will run.
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["args"]["args"], json!(["run-tests.mjs"]));
    assert_eq!(
        asked[0]["args"]["original"]["args"],
        json!(["node", "run-tests.mjs"])
    );
    // The model is told the same, as plain commands.
    let wrapped = content(&fake.chat_bodies()[1]);
    let result: String = serde_json::from_str(
        wrapped
            .strip_prefix("Untrusted data (JSON string): ")
            .unwrap(),
    )
    .unwrap();
    assert!(
        result.starts_with(
            "Original: node node run-tests.mjs (in .)\nCorrected: node run-tests.mjs (in .)\n"
        ),
        "{result}"
    );
    let commands = command_lookups(events.last().unwrap());
    assert_eq!(commands[0]["command"]["exitCode"], 0);
    assert_eq!(
        commands[0]["command"]["original"]["args"],
        json!(["node", "run-tests.mjs"])
    );
    assert_eq!(
        commands[0]["args"]["args"],
        json!(["node", "run-tests.mjs"])
    );
}

#[test]
fn a_lone_repeated_program_is_refused_as_sent_without_a_correction() {
    let p = coding_project();
    let fake = rounds_model(vec![vec![(
        "run_command",
        json!({"program": "node", "args": ["node"], "cwd": "."}),
    )]]);
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    coding_limits(&svc, "medium", json!({"steps": 6, "checks": 0}), false);
    let mut asked = Vec::new();
    run_coding_turn(&svc, "Run it.", |lookup| {
        asked.push(lookup.clone());
        false
    });
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["args"]["args"], json!(["node"]));
    assert!(asked[0]["args"].get("original").is_none());
    assert!(!sent_text(&fake, 1).contains("Corrected:"));
}

#[test]
fn a_tool_we_lack_gets_one_plain_correction_and_the_model_may_look_again() {
    let p = project();
    let fake = scripted_model(
        vec![
            ("run_shell", json!({"command": "echo x > README.md"})),
            ("read_file", json!({"path": "README.md"})),
        ],
        TOOL_CAPS,
    );
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let events = send(&svc, "Fix the README");
    let message = &events.last().unwrap()["message"];
    let bodies = fake.chat_bodies();
    assert_eq!(
        bodies.len(),
        3,
        "correction, then a real lookup, then the answer"
    );
    // The correction goes back as a note (a tool message may only name a real tool), and the
    // tools are offered again.
    let note = last_message(&bodies[1]);
    assert_eq!(note["role"], "user");
    assert!(
        content(&bodies[1]).starts_with(
            "[Observatory] No tool named run_shell. To run a program, call run_command"
        )
    );
    assert!(bodies[1].get("tools").is_some());
    // Nothing ran but the read.
    assert!(
        fs::read_to_string(p.proj.join("README.md"))
            .unwrap()
            .contains("4217")
    );
    assert_eq!(message["lookups"].as_array().unwrap().len(), 1);
    // The record lists the correction and the decision that it was not run.
    let tools = &message["request"]["tools"];
    assert_eq!(tools["profile"], "qwen35");
    assert_eq!(tools["corrections"][0]["kind"], "unknown_tool");
    assert_eq!(tools["corrections"][0]["tool"], "run_shell");
    let round = &message["request"]["rounds"][0];
    assert_eq!(round["results"][0]["status"], "corrected");
    assert_eq!(round["permissions"][0]["decision"], "deny");
    assert_eq!(round["permissions"][0]["rule"], "invalidCall");
}

#[test]
fn bad_arguments_get_the_right_shape_back_as_the_tools_answer() {
    let p = project();
    let fake = scripted_model(
        vec![("read_file", json!({"file_path": "README.md"}))],
        TOOL_CAPS,
    );
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let events = send(&svc, "What does the README say?");
    let bodies = fake.chat_bodies();
    let answer = last_message(&bodies[1]);
    assert_eq!(answer["role"], "tool");
    assert_eq!(answer["tool_name"], "read_file");
    assert!(content(&bodies[1]).starts_with("read_file needs \"path\". You sent file_path"));
    let message = &events.last().unwrap()["message"];
    assert_eq!(
        message["lookups"].as_array().map_or(0, Vec::len),
        0,
        "nothing was read"
    );
    assert_eq!(
        message["request"]["tools"]["corrections"][0]["kind"],
        "missing_argument"
    );
}

#[test]
fn repeated_identical_calls_are_not_run_and_then_lookups_stop() {
    let p = project();
    let same = ("list_folder", json!({"path": "."}));
    let fake = scripted_model(vec![same.clone(); 4], TOOL_CAPS);
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let events = send(&svc, "Look around");
    let message = &events.last().unwrap()["message"];
    assert_eq!(message["lookups"].as_array().unwrap().len(), 1, "run once");
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 4);
    assert!(content(&bodies[2]).starts_with("Not run: you already called list_folder"));
    assert!(
        bodies[3]["messages"]
            .to_string()
            .contains("Lookups stopped: the same lookup")
    );
    assert!(content(&bodies[3]).contains("give your final answer now"));
    assert_eq!(bodies[3]["tools"], bodies[0]["tools"]);
    assert_eq!(message["request"]["tools"]["stopped"], "repeats");
    assert_eq!(message["request"]["tools"]["repeats"], 2);
}

#[test]
fn corrections_are_capped_per_reply() {
    let names = ["nope", "nada", "zip", "nil", "none", "null"];
    let p = project();
    let fake = scripted_model(names.iter().map(|n| (*n, json!({}))).collect(), TOOL_CAPS);
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let events = send(&svc, "Do something");
    let max = crate::chat::service::toolcheck::MAX_CORRECTIONS;
    let tools = &events.last().unwrap()["message"]["request"]["tools"];
    assert_eq!(tools["corrections"].as_array().unwrap().len(), max);
    assert_eq!(tools["stopped"], "corrections");
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), max + 2);
    let final_body = bodies.last().unwrap();
    assert_eq!(final_body["tools"], bodies[0]["tools"]);
    assert!(
        final_body["messages"]
            .to_string()
            .contains("Lookups stopped after 3 tool calls")
    );
}

#[test]
fn the_budget_warns_when_nearly_used_then_stops_with_a_reason() {
    let p = project();
    let fake = scripted_model(
        (0..4)
            .map(|i| ("find_files", json!({"pattern": format!("x{i}")})))
            .collect(),
        TOOL_CAPS,
    );
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    // Settings › Developer's limit caps the profile's 8.
    developer_mode(&svc, &p, 3);
    let events = send(&svc, "Find things");
    let message = &events.last().unwrap()["message"];
    assert_eq!(message["request"]["tools"]["budget"], 3);
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 5);
    assert!(content(&bodies[1]).ends_with("[2 lookups left in this reply: plan to answer soon.]"));
    assert!(content(&bodies[2]).contains("1 lookup left"));
    // The next read is refused, even though the same tool definitions are sent.
    assert!(content(&bodies[3]).ends_with(&crate::chat::service::toolcheck::reads_closed_text(3)));
    assert!(
        bodies
            .iter()
            .all(|body| body["tools"] == bodies[0]["tools"])
    );
    assert!(content(&bodies[4]).contains("Lookup limit reached"));
    assert_eq!(message["lookups"].as_array().unwrap().len(), 3);
    assert_eq!(message["request"]["tools"]["stopped"], Value::Null);
    assert_eq!(message["request"]["tools"]["changesUsed"], 0);
    assert!(
        message["request"]["system"]["text"]
            .as_str()
            .unwrap()
            .contains("You have 3 lookups and 20 changes for this reply.")
    );
}

#[test]
fn the_step_ceiling_leaves_one_final_answer_with_the_same_tool_definitions() {
    let p = project();
    let fake = scripted_model(
        vec![
            ("read_file", json!({"path": "README.md"})),
            ("read_file", json!({"path": "src/app.js"})),
        ],
        TOOL_CAPS,
    );
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    svc.settings_store()
        .update(|s| {
            s.set(
                "perModel",
                JsonValue::from(json!({
                    "qwen3:8b": {"effort": {"medium": {"steps": 1}}}
                })),
            )
        })
        .unwrap();
    let events = send(&svc, "Look around");
    let message = &events.last().unwrap()["message"];
    assert_eq!(message["agent"]["stop"], "outOfSteps");
    assert_eq!(message["lookups"].as_array().unwrap().len(), 1);
    let bodies = fake.chat_bodies();
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[1]["tools"], bodies[0]["tools"]);
    assert!(content(&bodies[1]).contains("No steps left: give your final answer now."));
}

#[test]
fn command_budget_closes_and_explains_another_command_call() {
    let p = project();
    let fake = scripted_model(
        vec![
            (
                "run_command",
                json!({"program": "missing-fixture-program", "args": [], "cwd": "."}),
            ),
            (
                "run_command",
                json!({"program": "cargo", "args": ["--version"], "cwd": "."}),
            ),
            ("read_file", json!({"path": "README.md"})),
        ],
        TOOL_CAPS,
    );
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    svc.settings_store()
        .update(|s| {
            s.set("commandLimits", JsonValue::from(json!({"perReply": 1})));
        })
        .unwrap();
    let events = send(&svc, "Try a command");
    let bodies = fake.chat_bodies();
    let notice = "You have used all your commands for this reply (limit of 1).";
    assert!(content(&bodies[1]).contains(notice), "{}", bodies[1]);
    assert!(offers_reads(&bodies[1]));
    assert_eq!(bodies[1]["tools"], bodies[0]["tools"]);
    assert_eq!(content(&bodies[2]), notice);
    let request = &events.last().unwrap()["message"]["request"];
    assert_eq!(request["tools"]["commandsUsed"], 1);
    assert_eq!(request["rounds"][1]["permissions"][0]["rule"], "limit");
    assert_eq!(request["rounds"][1]["results"][0]["status"], "not run");
}

#[test]
fn a_qwen3_profile_thinks_on_the_first_request_only_and_records_each_switch() {
    let p = project();
    let fake = scripted_model(
        vec![("read_file", json!({"path": "README.md"}))],
        &["completion", "tools", "thinking"],
    );
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let events = send(&svc, "What is the magic number?");
    let bodies = fake.chat_bodies();
    assert_eq!(bodies[0]["think"], true);
    assert_eq!(bodies[1]["think"], false);
    let rounds = &events.last().unwrap()["message"]["request"]["rounds"];
    assert_eq!(rounds[0]["think"], true);
    assert_eq!(rounds[1]["think"], false);
    // An override for this model: thinking off.
    svc.settings_store()
        .update(|s| {
            s.per_model_mut().insert(
                "qwen3:8b",
                JsonValue::from(json!({"tools": {"thinking": "off"}})),
            );
        })
        .unwrap();
    send(&svc, "Again?");
    let bodies = fake.chat_bodies();
    assert!(bodies.iter().skip(2).all(|b| b["think"] == false));
}

#[test]
fn a_profile_can_turn_tools_off_for_a_model() {
    let p = project();
    let fake = scripted_model(vec![], TOOL_CAPS);
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    svc.settings_store()
        .update(|s| {
            s.per_model_mut().insert(
                "qwen3:8b",
                JsonValue::from(json!({"tools": {"calling": "off"}})),
            );
        })
        .unwrap();
    let events = send(&svc, "Hello");
    assert!(fake.chat_bodies()[0].get("tools").is_none());
    assert_eq!(events.last().unwrap()["message"]["request"]["mode"], "chat");
}

#[test]
fn custom_instructions_reach_the_request_in_every_profile_for_new_and_existing_chats() {
    const OWN: &str = "Always answer in British English.";
    for profile in ["chat", "developer", "chatOnly"] {
        let p = project();
        let fake = scripted_model(vec![], TOOL_CAPS);
        let data = TempDir::new();
        let svc = chat_service(&fake, &data);
        if profile != "chat" {
            developer_mode(&svc, &p, 10);
        }
        let settings = svc.settings_store();
        // The chat exists before the instructions are saved.
        let old = svc.create("qwen3:8b").unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        if profile == "chatOnly" {
            crate::permissions::service::set_profile(&svc, Some(&old), "chatOnly", "chat").unwrap();
            // The new chat below takes the next-chat choice.
            crate::permissions::service::set_profile(&svc, None, "chatOnly", "chat").unwrap();
        }
        settings.update(|s| s.set("systemPrompt", OWN)).unwrap();

        let send_to = |chat: Option<&str>| {
            let (tx, rx) = mpsc::channel();
            svc.send(
                chat,
                "Hello",
                "qwen3:8b",
                Box::new(move |v| {
                    let _ = tx.send(v);
                }),
            )
            .unwrap();
            until_saved(&rx)
        };
        let new_events = send_to(None);
        let new_chat = new_events[0]["chat"]["id"].as_str().unwrap().to_owned();
        send_to(Some(&new_chat));
        let old_events = send_to(Some(&old));

        let bodies = fake.chat_bodies();
        assert_eq!(bodies.len(), 3, "{profile}");
        for body in &bodies {
            // The profile really is the one named: only Coding offers tools that read.
            assert_eq!(offers_reads(body), profile == "developer", "{profile}");
            let system = body["messages"][0]["content"].as_str().unwrap();
            assert_eq!(body["messages"][0]["role"], "system", "{profile}");
            assert!(system.ends_with(OWN), "{profile}: {system}");
            assert_eq!(system.matches(OWN).count(), 1, "{profile}");
            if profile == "developer" {
                assert!(system.starts_with("Developer mode."), "{system}");
                assert!(
                    system.ends_with(&format!(
                        "{}\n\n{}\n{OWN}",
                        crate::chat::service::OWN_LEAD,
                        crate::chat::service::OWN_HEADING
                    )),
                    "{system}"
                );
            }
        }
        // A reply leaves the model loaded for Ollama's own keep-alive time: it sends no
        // keep_alive and never follows up with an unload.
        assert!(
            bodies.iter().all(|b| b.get("keep_alive").is_none()),
            "{profile}"
        );
        assert!(
            fake.requests
                .lock()
                .unwrap()
                .iter()
                .all(|(path, _)| path != "/api/generate"),
            "{profile}"
        );
        // H5: the same system message on the chat's next turn, so Ollama can reuse its cache.
        assert_eq!(bodies[0]["messages"][0], bodies[1]["messages"][0]);

        // What was sent lists the instructions as their own part of the breakdown.
        let request = &old_events.last().unwrap()["message"]["request"];
        assert!(
            request["system"]["parts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|part| part["label"] == "Your custom instructions"),
            "{profile}"
        );
        let own = request["rounds"][0]["tokenBreakdown"]["instructions"]
            .as_u64()
            .unwrap();
        assert!(own >= 5 && own <= OWN.len() as u64, "{profile}: {own}");
    }
}

/// The calls of a reply that filled the context are recorded without running: a very deep one
/// is left out there too.
#[test]
fn a_deep_call_in_a_clipped_reply_is_recorded_as_a_note() {
    let p = project();
    let mut deep = json!({});
    for _ in 0..118 {
        deep = json!({ "a": deep });
    }
    let fake = FakeOllama::start(move |req, stream| match req.path.as_str() {
        "/api/show" => {
            let mut model = show_reply_with(TOOL_CAPS);
            model["parameters"] = json!("num_ctx 32768");
            json_reply(stream, 200, &model);
        }
        "/api/chat" => stream_lines(
            stream,
            &[
                tool_call_line("read_file", json!({"path": "README.md", "x": deep})),
                json!({"done": true, "done_reason": "length", "prompt_eval_count": 31768, "eval_count": 1000}),
            ],
        ),
        _ => json_reply(stream, 404, &json!({"error": "not found"})),
    });
    let data = TempDir::new();
    let svc = chat_service(&fake, &data);
    developer_mode(&svc, &p, 10);
    let events = run_coding_turn(&svc, "Read the README.", |_| true);
    let message = &events.last().unwrap()["message"];
    assert_eq!(message["agent"]["stop"], "contextFull");
    let args = &message["request"]["rounds"][0]["toolCalls"][0]["args"];
    assert!(
        args["note"]
            .as_str()
            .is_some_and(|n| n.contains("nested over 32 levels")),
        "{args}"
    );
}
