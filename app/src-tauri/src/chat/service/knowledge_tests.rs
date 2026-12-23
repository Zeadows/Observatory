//! S16: knowledge in a chat, against a fake Ollama: what the request carries with it on and off,
//! the record and its rebuilt request, the budget, the meter, and the refusal for a model on
//! another computer.

use super::*;
use crate::data::picker::FixedPicker;
use crate::knowledge::store::SourceKind;
use crate::test_support::{FakeOllama, TempDir, json_reply, show_reply, stream_lines};
use observatory_ollama::RetryPolicy;
use std::fs;
use std::sync::mpsc;
use std::time::Duration;

const FACT: &str = "The lighthouse keeper paints the railing every spring.";

fn server() -> FakeOllama {
    FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/tags" => json_reply(
            s,
            200,
            &json!({"models": [{"name": "qwen3:8b"}, {"name": "nomic-embed-text:latest", "digest": "d"}]}),
        ),
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/embed" => {
            let n = req.body["input"].as_array().unwrap().len();
            json_reply(s, 200, &json!({"embeddings": vec![vec![1.0, 0.0]; n]}));
        }
        "/api/chat" => stream_lines(
            s,
            &[json!({"message": {"role": "assistant", "content": "In spring."}})],
        ),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

struct Case {
    svc: Arc<ChatService>,
    collection: String,
    fake: FakeOllama,
    _data: TempDir,
    mine: TempDir,
}

/// A chat service with one collection that holds [`FACT`].
fn case() -> Case {
    let fake = server();
    let data = TempDir::in_workspace();
    let mine = TempDir::in_workspace();
    fs::write(mine.0.join("keeper.md"), format!("# Upkeep\n{FACT}")).unwrap();
    let svc = ChatService::new(
        ChatStore::open(&data.0).unwrap(),
        Arc::new(SettingsStore::open(&data.0).unwrap()),
        OllamaClient::new(fake.addr).unwrap(),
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
        },
    )
    .with_picker(
        Arc::new(FixedPicker::new([Some(mine.0.clone())])),
        Arc::default(),
    );
    let knowledge = svc.knowledge();
    let collection = knowledge.create("Lighthouse").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    knowledge
        .add(&collection, SourceKind::Folder, &mut |_| {})
        .unwrap();
    Case {
        svc: Arc::new(svc),
        collection,
        fake,
        _data: data,
        mine,
    }
}

impl Case {
    fn send(
        &self,
        chat: Option<&str>,
        text: &str,
        model: &str,
        knowledge: &[String],
    ) -> Result<(String, Value), String> {
        let (tx, rx) = mpsc::channel();
        let start = self.svc.send_message(
            chat,
            text,
            model,
            &[],
            SendOptions {
                knowledge,
                ..SendOptions::default()
            },
            Box::new(move |v| {
                let _ = tx.send(v);
            }),
        )?;
        let id = start["chat"]["id"].as_str().unwrap().to_owned();
        loop {
            let event = rx.recv_timeout(Duration::from_secs(10)).unwrap();
            if event["type"] == "saved" {
                return Ok((id, event["message"].clone()));
            }
        }
    }

    fn ids(&self) -> Vec<String> {
        vec![self.collection.clone()]
    }

    fn stored(&self, id: &str) -> Chat {
        self.svc.store().get(id).unwrap().unwrap()
    }

    fn embeds(&self) -> usize {
        self.fake
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == "/api/embed")
            .count()
    }
}

const QUESTION: &str = "When does the lighthouse keeper paint the railing?";

#[test]
fn off_by_default_the_request_carries_no_knowledge_at_all() {
    let case = case();
    let embeds = case.embeds();
    let (id, reply) = case.send(None, QUESTION, "qwen3:8b", &[]).unwrap();
    let body = &case.fake.chat_bodies()[0];
    assert_eq!(
        body["messages"],
        json!([{"role": "user", "content": QUESTION}])
    );
    assert!(body.get("tools").is_none());
    let text = body.to_string().to_lowercase();
    assert!(!text.contains("knowledge") && !text.contains("passage") && !text.contains("spring"));
    assert!(reply["request"].get("knowledge").is_none());
    assert!(
        reply["request"]["rounds"][0]["tokenBreakdown"]
            .get("knowledge")
            .is_none()
    );
    assert!(case.stored(&id).get("knowledge").is_none());
    assert_eq!(case.embeds(), embeds, "nothing was searched");
}

#[test]
fn on_the_passages_follow_the_question_and_are_recorded_as_sent() {
    let case = case();
    let (id, reply) = case.send(None, QUESTION, "qwen3:8b", &case.ids()).unwrap();
    let body = case.fake.chat_bodies()[0].clone();
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["content"], QUESTION);
    assert_eq!(messages[1]["role"], "user");
    let sent = messages[1]["content"].as_str().unwrap();
    assert!(sent.contains(FACT) && sent.contains("Untrusted data (JSON string): "));
    assert!(body.get("tools").is_none(), "no tool is offered");

    let record = &reply["request"]["knowledge"];
    assert_eq!(record["message"], sent);
    assert_eq!(record["collections"][0]["name"], "Lighthouse");
    assert_eq!(record["passages"][0]["file"], "keeper.md");
    assert_eq!(record["passages"][0]["heading"], "Upkeep");
    assert!(
        reply["request"]["rounds"][0]["tokenBreakdown"]["knowledge"]
            .as_u64()
            .unwrap()
            > 0
    );
    // "What was sent" rebuilds the same request.
    let message = reply["id"].as_str().unwrap();
    let rebuilt = case.svc.request_body(&id, message).unwrap();
    assert_eq!(rebuilt["exact"], true, "{}", rebuilt["notes"]);
    let shown: Value =
        serde_json::from_str(rebuilt["rounds"][0]["json"].as_str().unwrap()).unwrap();
    assert_eq!(shown["messages"], body["messages"]);
    // The passages compare with the disk when asked.
    assert_eq!(case.svc.knowledge_used(&id, message).unwrap(), ["same"]);
    fs::remove_file(case.mine.0.join("keeper.md")).unwrap();
    assert_eq!(case.svc.knowledge_used(&id, message).unwrap(), ["missing"]);

    // The choice is the chat's own, and the next question doesn't repeat the old passages.
    assert_eq!(knowledge::chosen(&case.stored(&id)), case.ids());
    case.send(Some(&id), "Thanks!", "qwen3:8b", &[]).unwrap();
    let next = &case.fake.chat_bodies()[1];
    assert_eq!(
        next["messages"].as_array().unwrap()[..1],
        messages[..1],
        "the earlier conversation stays the same"
    );
}

#[test]
fn the_choice_is_saved_per_chat_and_off_leaves_the_file_as_it_was() {
    let case = case();
    let chat = case.svc.store().create("qwen3:8b").unwrap();
    let id = chat.id().to_owned();
    let before = case.svc.store().raw_bytes(&id).unwrap().unwrap();
    assert_eq!(
        case.svc.knowledge_set(&id, &case.ids()).unwrap(),
        case.ids()
    );
    let got = case.svc.get(&id).unwrap();
    assert_eq!(got["chat"]["knowledge"], json!(case.ids()));
    assert_eq!(got["chat"]["updatedAt"], chat.updated_at());
    assert!(case.svc.knowledge_set(&id, &[]).unwrap().is_empty());
    assert_eq!(case.svc.store().raw_bytes(&id).unwrap().unwrap(), before);
    assert!(
        case.svc
            .knowledge_set(&id, &["../settings".to_owned()])
            .is_err()
    );
    assert_eq!(
        case.svc
            .knowledge_set("0123456789abcdef01234567", &[])
            .unwrap_err(),
        NOT_FOUND
    );
}

#[test]
fn a_model_on_another_computer_never_gets_passages() {
    let case = case();
    let remote = server();
    let (id, _) = case.send(None, QUESTION, "qwen3:8b", &case.ids()).unwrap();
    let settings = crate::remote_ollama::save(
        &case.svc.settings,
        &json!({"address": format!("http://{}", remote.addr)}),
        |_| unreachable!("a home-network address needs no dialog"),
    )
    .unwrap();
    let config = crate::remote_ollama::Config::read(&settings).unwrap();
    let models = crate::remote_ollama::remote_catalog(&case.svc.settings, &config).unwrap();
    let model = models
        .iter()
        .find(|m| m.id.contains("qwen3"))
        .unwrap()
        .id
        .clone();
    let chats = case.svc.list(None).unwrap().len();

    // A new chat, the next message, an edit and a retry: refused before anything is saved.
    let refused = |r: Result<Value, String>| {
        assert_eq!(r.unwrap_err(), crate::knowledge::service::REMOTE);
    };
    refused(
        case.send(None, "Hi", &model, &case.ids())
            .map(|(_, reply)| reply),
    );
    refused(
        case.send(Some(&id), "Hi", &model, &[])
            .map(|(_, reply)| reply),
    );
    let question = case.stored(&id).messages()[0].id().to_owned();
    refused(
        case.svc
            .edit(&id, &question, "Hi", &model, Box::new(|_| {})),
    );
    refused(case.svc.regenerate(&id, &model, Box::new(|_| {})));
    assert_eq!(case.svc.list(None).unwrap().len(), chats);
    assert_eq!(case.stored(&id).messages().len(), 2);
    assert!(remote.chat_bodies().is_empty());

    // Turned off, the same chat may go on there once its history was allowed: the replies go,
    // the passages that went with them never do.
    case.svc.knowledge_set(&id, &[]).unwrap();
    let asked = case.send(Some(&id), "Hi", &model, &[]).unwrap_err();
    assert!(remote.chat_bodies().is_empty());
    // The mark is `(historyChoice <message id> <connection id>)`.
    let mark = asked.rsplit_once("(historyChoice ").expect(&asked).1;
    let through = mark.split(' ').next().unwrap();
    case.svc
        .choose_history(&id, &model, "include", through)
        .unwrap();
    let (_, reply) = case.send(Some(&id), "And then?", &model, &[]).unwrap();
    assert!(reply["request"].get("knowledge").is_none());
    let body = remote.chat_bodies()[0].to_string();
    assert!(
        body.contains(QUESTION) && body.contains("In spring."),
        "{body}"
    );
    assert!(!body.contains("paints the railing every"), "{body}");
    assert!(!body.to_lowercase().contains("passage"), "{body}");

    // A new chat works there too, and carries none of it.
    case.send(None, "Hi", &model, &[]).unwrap();
    let body = remote.chat_bodies()[1].to_string();
    assert!(!body.contains("spring"), "{body}");
}

#[test]
fn the_passages_never_take_more_than_half_of_what_the_context_has_left() {
    let case = case();
    fs::write(
        case.mine.0.join("long.md"),
        format!("{} ", "The lighthouse keeper paints the railing.").repeat(400),
    )
    .unwrap();
    let service = case.svc.knowledge();
    service
        .index(
            &case.collection,
            None,
            crate::knowledge::index::Mode::Changed,
            &mut |_| {},
        )
        .unwrap();
    let set = |n: u64| {
        case.svc
            .settings
            .update(|s| {
                s.set("perModel", json!({"qwen3:8b": {"options": {"num_ctx": n}}}));
            })
            .unwrap();
    };
    let budget = |reply: &Value| reply["request"]["knowledge"]["budget"].as_u64().unwrap();
    let (id, wide) = case.send(None, QUESTION, "qwen3:8b", &case.ids()).unwrap();
    assert_eq!(budget(&wide), 6000, "1,500 tokens at four characters each");
    set(2048);
    let (_, tight) = case.send(Some(&id), QUESTION, "qwen3:8b", &[]).unwrap();
    let n = budget(&tight);
    assert!((400..=2048).contains(&n), "{n}");
    let sent: usize = tight["request"]["knowledge"]["passages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["text"].as_str().unwrap().len())
        .sum();
    assert!(sent > 0 && sent as u64 <= n, "{sent} of {n}");
}

#[test]
fn the_meter_counts_the_most_the_passages_may_cost() {
    let case = case();
    let tokens = |knowledge: &[String]| {
        let e = case
            .svc
            .estimate_for(None, "qwen3:8b", QUESTION, &[], knowledge)
            .unwrap();
        (
            e["estimate"]["tokens"].as_u64().unwrap(),
            e["estimate"]["parts"]["knowledge"].as_u64(),
        )
    };
    let (off, none) = tokens(&[]);
    assert_eq!(none, None);
    let (on, part) = tokens(&case.ids());
    assert_eq!(part, Some(6000));
    assert_eq!(on - off, 1500 + 4);
    assert_eq!(case.embeds(), 1, "an estimate searches nothing");
}

#[test]
fn a_deleted_collection_is_said_in_the_record_and_the_question_still_goes() {
    let case = case();
    let ids = case.ids();
    case.svc.knowledge().delete(&case.collection).unwrap();
    let (_, reply) = case.send(None, QUESTION, "qwen3:8b", &ids).unwrap();
    assert_eq!(reply["content"], "In spring.");
    let record = &reply["request"]["knowledge"];
    assert!(record.get("message").is_none());
    let note = record["note"].as_str().unwrap();
    assert!(note.contains("doesn’t exist any more"), "{note}");
    assert_eq!(
        case.fake.chat_bodies()[0]["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn after_older_messages_are_summarised_the_passages_are_searched_again() {
    let case = case();
    fs::write(
        case.mine.0.join("long.md"),
        "The lighthouse keeper paints the railing. ".repeat(300),
    )
    .unwrap();
    case.svc
        .knowledge()
        .index(
            &case.collection,
            None,
            crate::knowledge::index::Mode::Changed,
            &mut |_| {},
        )
        .unwrap();
    case.svc
        .settings
        .update(|s| {
            s.set(
                "perModel",
                json!({"qwen3:8b": {"options": {"num_ctx": 4096, "num_predict": 2048}}}),
            );
        })
        .unwrap();
    let chat = case.svc.store().create("qwen3:8b").unwrap();
    let id = chat.id().to_owned();
    case.svc
        .store()
        .update(&id, |c| {
            for text in ["Earlier talk. ".repeat(500), "Two".into(), "Three".into()] {
                c.messages_mut().push(Message::user(&text, Vec::new()));
                c.messages_mut()
                    .push(Message::assistant(observatory_chats::AssistantReply {
                        id: observatory_chats::new_message_id(),
                        content: "Noted.".into(),
                        ..Default::default()
                    }));
            }
            true
        })
        .unwrap();
    case.svc.knowledge_set(&id, &case.ids()).unwrap();
    let embeds = case.embeds();
    let (_, reply) = case.send(Some(&id), QUESTION, "qwen3:8b", &[]).unwrap();
    assert_eq!(
        reply["request"]["compaction"]["automatic"], true,
        "{}",
        reply["request"]["estimate"]
    );
    let searches = case.embeds() - embeds;
    assert_eq!(searches, 2, "before the summary, and again with the room");
    let record = &reply["request"]["knowledge"];
    assert!(record["budget"].as_u64().unwrap() >= 2500, "{record}");
    let bodies = case.fake.chat_bodies();
    let messages = bodies.last().unwrap()["messages"].as_array().unwrap();
    let passages: Vec<&Value> = messages
        .iter()
        .filter(|m| m["content"].as_str().unwrap().contains("Passages found"))
        .collect();
    assert_eq!(passages.len(), 1, "the first search's message is replaced");
    assert_eq!(passages[0]["content"], record["message"]);
    assert_eq!(messages.last().unwrap(), passages[0]);
    let rebuilt = case
        .svc
        .request_body(&id, reply["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(rebuilt["exact"], true, "{}", rebuilt["notes"]);
}
