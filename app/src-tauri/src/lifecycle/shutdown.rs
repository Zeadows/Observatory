//! Orderly shutdown (report 01 R4, owner decision D8): when the window closes or the app is
//! told to exit, Observatory ends what it owns and nothing else.
//!
//! Tauri's `App::run` ends the process with `std::process::exit` after the `RunEvent::Exit`
//! handler returns, so managed state is never dropped. Everything that has to happen at exit
//! therefore happens here, explicitly, in this order:
//! 1. every running chat reply is stopped as Stop does, and its partial text is saved with
//!    `stopped: true` (bounded wait, [`REPLY_SAVE_WAIT`]);
//!    S6a: the chat index is then saved, so the next start lists chats without reading them;
//!    D20: then every plug-in is stopped: its input is closed, it gets two seconds, and its
//!    whole process tree is ended (its Job Object is the backstop for a crash);
//! 2. the side chat is stopped (it is never saved, by design);
//!    S17: a running workflow is stopped, and what it had done is saved;
//! 3. the telemetry sampler is stopped and joined, and nvidia-smi is ended and its reader
//!    joined (the kill-on-close Job Object in `observatory-core/src/child.rs` stays as the
//!    backstop for a crash);
//! 4. a final log line.
//!
//! Only Observatory's own threads and child processes are touched: Ollama keeps running (it is
//! the owner's service), and the browser or Explorer windows Observatory opened stay open.

use crate::applog;
use crate::chat::service::ChatService;
use std::time::{Duration, Instant};

/// How long exit waits for running replies to save their partial text. Ollama is local and the
/// save is one file, so this is normally a few milliseconds; the bound keeps a stalled Ollama
/// from holding the exit.
pub const REPLY_SAVE_WAIT: Duration = Duration::from_secs(3);

/// Step 1: stops every running reply and waits (bounded) until each one has saved. Returns
/// `(stopped, still running)`.
pub fn stop_replies(chat: &ChatService, wait: Duration) -> (usize, usize) {
    chat.stop_all(wait)
}

/// What [`run`] did, for the log and the tests.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub replies_stopped: usize,
    pub replies_unsaved: usize,
    pub plugins_stopped: usize,
    pub side_chat_stopped: bool,
    pub telemetry_stopped: bool,
    /// S17: a workflow was running.
    pub workflow_stopped: bool,
}

impl Report {
    pub fn log_line(&self, took: Duration) -> String {
        format!(
            "shutdown: stopped {} {} ({} not saved in time), {} plug-ins, side chat {}, workflow {}, telemetry {}, took {} ms",
            self.replies_stopped,
            if self.replies_stopped == 1 {
                "reply"
            } else {
                "replies"
            },
            self.replies_unsaved,
            self.plugins_stopped,
            if self.side_chat_stopped {
                "stopped"
            } else {
                "idle"
            },
            if self.workflow_stopped {
                "stopped"
            } else {
                "idle"
            },
            if self.telemetry_stopped {
                "stopped"
            } else {
                "not running"
            },
            took.as_millis()
        )
    }
}

/// The whole shutdown over whatever parts started (a fatal start-up fault starts none).
pub fn run(
    chat: Option<&ChatService>,
    side: Option<&crate::side_chat::service::SideChatService>,
    workflows: Option<&crate::workflows::service::WorkflowService>,
    telemetry: Option<&crate::telemetry::bridge::TelemetryBridge>,
) -> Report {
    let started = Instant::now();
    applog::info("shutdown: started");
    let mut report = Report::default();
    if let Some(chat) = chat {
        let (stopped, unsaved) = stop_replies(chat, REPLY_SAVE_WAIT);
        report.replies_stopped = stopped;
        report.replies_unsaved = unsaved;
        // S6a: a cache only; a failure costs the next start some time, never data.
        chat.flush_index();
        report.plugins_stopped = chat.plugins.stop_all();
    }
    if let Some(side) = side {
        report.side_chat_stopped = side.stop();
    }
    if let Some(workflows) = workflows {
        report.workflow_stopped = workflows.stop_and_wait(REPLY_SAVE_WAIT).0;
    }
    if let Some(telemetry) = telemetry {
        report.telemetry_stopped = telemetry.shutdown();
    }
    applog::info(&report.log_line(started.elapsed()));
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::service::Sink;
    use crate::test_support::*;
    use observatory_chats::{ChatStore, SettingsStore};
    use observatory_ollama::{OllamaClient, RetryPolicy, StreamConfig};
    use serde_json::{Value, json};
    use std::net::TcpStream;
    use std::sync::{Arc, mpsc};

    /// The fake Ollama streams one piece of the reply, then stalls (as a slow model would).
    fn stalling_ollama() -> FakeOllama {
        FakeOllama::start(|req, s: &mut TcpStream| match req.path.as_str() {
            "/api/show" => json_reply(s, 200, &show_reply(false)),
            "/api/chat" => {
                stream_head(s);
                let _ = chunk_line(
                    s,
                    json!({"message": {"role": "assistant", "content": "Partial"}}),
                );
                let until = Instant::now() + Duration::from_secs(8);
                while Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            _ => json_reply(s, 404, &json!({"error": "not found"})),
        })
    }

    fn service(fake: &FakeOllama, dir: &TempDir) -> Arc<ChatService> {
        Arc::new(ChatService::new(
            ChatStore::open(&dir.0).unwrap(),
            Arc::new(SettingsStore::open(&dir.0).unwrap()),
            OllamaClient::new(fake.addr).unwrap(),
            StreamConfig {
                first_byte_timeout: Duration::from_secs(5),
                stall_timeout: Duration::from_secs(30),
                retry: RetryPolicy {
                    max_attempts: 1,
                    initial_delay: Duration::from_millis(1),
                    multiplier: 1.0,
                    max_delay: Duration::from_millis(1),
                },
                max_line_bytes: 1024 * 1024,
            },
        ))
    }

    fn sink() -> (Sink, mpsc::Receiver<Value>) {
        let (tx, rx) = mpsc::channel();
        (
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
            rx,
        )
    }

    #[test]
    fn exit_saves_a_streaming_reply_as_stopped_within_the_bound() {
        let fake = stalling_ollama();
        let dir = TempDir::new();
        let svc = service(&fake, &dir);
        let (sink, rx) = sink();
        let start = svc.send(None, "Tell me a story", "qwen3:8b", sink).unwrap();
        let chat_id = start["chat"]["id"].as_str().unwrap().to_owned();
        // Wait until the first piece of the reply has arrived.
        loop {
            let e = rx.recv_timeout(Duration::from_secs(10)).expect("an event");
            if e["type"] == "text_delta" {
                break;
            }
        }
        assert!(svc.is_busy(&chat_id));

        let began = Instant::now();
        let report = run(Some(&svc), None, None, None);
        assert!(began.elapsed() < REPLY_SAVE_WAIT, "{:?}", began.elapsed());
        assert_eq!(report.replies_stopped, 1);
        assert_eq!(report.replies_unsaved, 0);
        assert!(!svc.is_busy(&chat_id));

        // The chat file holds the question and the partial reply, marked stopped.
        let stored = svc.get(&chat_id).unwrap();
        let messages = stored["chat"]["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1]["role"], "assistant");
        assert_eq!(messages[1]["content"], "Partial");
        assert_eq!(messages[1]["stopped"], true);
        assert_eq!(messages[1]["error"], Value::Null);
        let _ = std::fs::remove_dir_all(&dir.0);
    }

    /// D20: the plug-in and the process it started are gone when exit has finished.
    #[test]
    fn exit_ends_a_running_plugin_and_its_child() {
        use crate::mcp::{config, manager::Target, tests as plugin};
        use observatory_ollama::CancelToken;
        let fake = stalling_ollama();
        let dir = TempDir::in_workspace();
        let svc = service(&fake, &dir);
        let entry = plugin::fake_entry("fake", &plugin::fake_program(&dir.0), &[]);
        svc.settings_store()
            .update(|s| config::store(s, svc.plugins.key(), std::slice::from_ref(&entry)))
            .unwrap();
        let cancel = CancelToken::new();
        let live = svc.plugins.ensure("fake", &cancel).unwrap();
        let spawn = live.tools().into_iter().find(|t| t.name == "spawn");
        let child: u32 = svc
            .plugins
            .call(
                &Target {
                    server: "fake",
                    tool: "spawn",
                    fingerprint: &spawn.unwrap().fingerprint,
                },
                &json!({}),
                &cancel,
            )
            .text
            .parse()
            .unwrap();
        let pid = live.pid();
        assert!(plugin::alive(pid) && plugin::alive(child));
        let report = run(Some(&svc), None, None, None);
        assert_eq!(report.plugins_stopped, 1);
        plugin::wait_until("both ended", || {
            !plugin::alive(pid) && !plugin::alive(child)
        });
    }

    #[test]
    fn exit_with_nothing_running_is_immediate() {
        let fake = stalling_ollama();
        let dir = TempDir::new();
        let svc = service(&fake, &dir);
        let began = Instant::now();
        let report = run(Some(&svc), None, None, None);
        assert!(began.elapsed() < Duration::from_millis(500));
        assert_eq!(report, Report::default());
        let _ = std::fs::remove_dir_all(&dir.0);
    }

    #[test]
    fn the_log_line_counts_without_any_text() {
        let r = Report {
            replies_stopped: 1,
            replies_unsaved: 0,
            plugins_stopped: 2,
            side_chat_stopped: false,
            telemetry_stopped: true,
            workflow_stopped: false,
        };
        assert_eq!(
            r.log_line(Duration::from_millis(12)),
            "shutdown: stopped 1 reply (0 not saved in time), 2 plug-ins, side chat idle, workflow idle, telemetry stopped, took 12 ms"
        );
    }
}
