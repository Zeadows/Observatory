//! Stage S6a against the fake Ollama: versions of messages (branching on edit and
//! regenerate). The conversation shown stays in `messages`; the versions not shown are kept
//! under `branches`. Covers switching, editing within a version, regenerating repeatedly,
//! summaries, "What was sent", the trash, the JSON export, and refusals. Never talks to the
//! real Ollama.

use super::*;
use crate::test_support::{
    FakeOllama, TempDir, chunk_line, done_line_for, end_chunks, json_reply, show_reply, stream_head,
};
use observatory_chats::{AssistantReply, BRANCHES, local_v1, new_chat_id, new_message_id};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

fn config() -> StreamConfig {
    StreamConfig {
        first_byte_timeout: Duration::from_secs(5),
        stall_timeout: Duration::from_secs(10),
        retry: observatory_ollama::RetryPolicy {
            max_attempts: 1,
            initial_delay: Duration::from_millis(10),
            multiplier: 1.0,
            max_delay: Duration::from_millis(10),
        },
        max_line_bytes: 1024 * 1024,
    }
}

fn service(addr: SocketAddr, dir: &TempDir) -> Arc<ChatService> {
    Arc::new(ChatService::new(
        ChatStore::open(&dir.0).unwrap(),
        Arc::new(SettingsStore::open(&dir.0).unwrap()),
        OllamaClient::new(addr).unwrap(),
        config(),
    ))
}

fn channel() -> (Sink, Receiver<Value>) {
    let (tx, rx) = mpsc::channel();
    (
        Box::new(move |v| {
            let _ = tx.send(v);
        }),
        rx,
    )
}

fn until_saved(rx: &Receiver<Value>) -> Vec<Value> {
    let mut events = Vec::new();
    loop {
        let e = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("an event within 10 s");
        let last = e["type"] == "saved";
        events.push(e);
        if last {
            return events;
        }
    }
}

/// A fake model that answers "Reply 1", "Reply 2", … in order, so every version differs.
/// While `hold` is set it keeps a reply open (for the busy test).
fn numbered_fake(hold: Arc<std::sync::atomic::AtomicBool>) -> FakeOllama {
    let n = Arc::new(AtomicUsize::new(0));
    FakeOllama::start(move |req, s| match req.path.as_str() {
        "/api/show" => json_reply(s, 200, &show_reply(false)),
        "/api/chat" => {
            let k = n.fetch_add(1, Ordering::SeqCst) + 1;
            stream_head(s);
            chunk_line(
                s,
                json!({"message": {"role": "assistant", "content": format!("Reply {k}")}}),
            )
            .unwrap();
            if hold.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1500));
            }
            chunk_line(s, done_line_for(&req.body)).unwrap();
            end_chunks(s);
        }
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

fn keys(v: &Value) -> Vec<&str> {
    let mut k: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    k.sort_unstable();
    k
}

fn fake() -> FakeOllama {
    numbered_fake(Arc::new(std::sync::atomic::AtomicBool::new(false)))
}

/// Sends `text` (in a new chat when `chat` is None) and waits for the reply to be saved.
/// Returns the `start` and `saved` events.
fn send(svc: &Arc<ChatService>, chat: Option<&str>, text: &str) -> (Value, Value) {
    let (sink, rx) = channel();
    let start = svc.send(chat, text, "qwen3:8b", sink).unwrap();
    let saved = until_saved(&rx).pop().unwrap();
    (start, saved)
}

fn edit(svc: &Arc<ChatService>, chat: &str, message: &str, text: &str) -> (Value, Value) {
    let (sink, rx) = channel();
    let start = svc.edit(chat, message, text, "qwen3:8b", sink).unwrap();
    let saved = until_saved(&rx).pop().unwrap();
    (start, saved)
}

fn regenerate(svc: &Arc<ChatService>, chat: &str) -> (Value, Value) {
    let (sink, rx) = channel();
    let start = svc.regenerate(chat, "qwen3:8b", sink).unwrap();
    let saved = until_saved(&rx).pop().unwrap();
    (start, saved)
}

fn stored(svc: &ChatService, id: &str) -> Chat {
    svc.store().get(id).unwrap().unwrap()
}

fn contents(chat: &Chat) -> Vec<String> {
    chat.messages()
        .iter()
        .map(|m| m.content().to_owned())
        .collect()
}

fn ids_of(chat: &Chat) -> Vec<String> {
    chat.messages().iter().map(|m| m.id().to_owned()).collect()
}

/// Every message in the chat, shown or not, by id (nothing is ever lost).
fn every_id(chat: &Chat) -> Vec<String> {
    let mut all: Vec<String> = ids_of(chat);
    all.extend(chat.branch_messages().iter().map(|m| m.id().to_owned()));
    all.sort();
    all
}

fn sent_texts(body: &Value) -> Vec<String> {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// A three-turn chat made through the real send path, so every reply has its request record.
fn three_turns(svc: &Arc<ChatService>) -> (String, Chat) {
    let (start, _) = send(svc, None, "Q1");
    let id = start["chat"]["id"].as_str().unwrap().to_owned();
    send(svc, Some(&id), "Q2");
    send(svc, Some(&id), "Q3");
    let chat = stored(svc, &id);
    assert_eq!(
        contents(&chat),
        ["Q1", "Reply 1", "Q2", "Reply 2", "Q3", "Reply 3"]
    );
    (id, chat)
}

#[test]
fn editing_an_earlier_question_sends_only_the_new_path_and_keeps_the_rest_as_a_version() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let (id, original) = three_turns(&svc);
    let old = ids_of(&original);

    let (start, saved) = edit(&svc, &id, &old[0], "Q1, changed");
    // The model saw only the edited question: nothing from the version it replaced.
    let body = fake.chat_bodies().pop().unwrap();
    assert_eq!(sent_texts(&body), ["Q1, changed"]);
    let new_q = start["userMessage"]["id"].as_str().unwrap().to_owned();
    assert_eq!(start["replacedId"], old[0].as_str());
    assert_eq!(start["chat"]["message_count"], 1);
    assert_eq!(
        start["chat"]["title"], "Q1, changed",
        "a first message sets the title"
    );
    assert_eq!(start["versions"][&new_q]["count"], 2);
    assert_eq!(start["versions"][&new_q]["index"], 2);
    assert_eq!(saved["versions"][&new_q]["ids"], json!([old[0], new_q]));

    let chat = stored(&svc, &id);
    assert_eq!(contents(&chat), ["Q1, changed", "Reply 4"]);
    // Every old message is kept, unchanged.
    let kept = chat.branch_messages();
    assert_eq!(kept.as_slice(), original.messages());
    // "What was sent" for the new reply lists only the new path and rebuilds exactly.
    let record = &saved["message"]["request"];
    assert_eq!(record["history"]["count"], 1);
    let reply_id = saved["message"]["id"].as_str().unwrap();
    let rebuilt = svc.request_body(&id, reply_id).unwrap();
    assert_eq!(rebuilt["exact"], true, "{rebuilt}");
    let rebuilt_body: Value =
        serde_json::from_str(rebuilt["rounds"][0]["json"].as_str().unwrap()).unwrap();
    assert_eq!(rebuilt_body, body);
}

#[test]
fn switching_versions_moves_nothing_in_the_list_and_keeps_what_was_sent_correct() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let (id, original) = three_turns(&svc);
    let old = ids_of(&original);
    let (start, _) = edit(&svc, &id, &old[2], "Q2, changed");
    let new_q = start["userMessage"]["id"].as_str().unwrap().to_owned();
    // A newer chat, so the list order is visible.
    let (other, _) = send(&svc, None, "Another chat");
    let other = other["chat"]["id"].as_str().unwrap().to_owned();
    let order = |svc: &ChatService| -> Vec<String> {
        svc.list(None).unwrap().into_iter().map(|s| s.id).collect()
    };
    let before_order = order(&svc);
    assert_eq!(before_order, [other.clone(), id.clone()]);
    let edited = stored(&svc, &id);
    let all = every_id(&edited);

    // Back to the original second question: the original conversation is shown again.
    let reply = svc.switch_version(&id, &old[2]).unwrap();
    assert_eq!(keys(&reply), ["asking", "busy", "chat", "versions"]);
    assert!(
        reply["chat"].get(BRANCHES).is_none(),
        "the page gets only the shown path"
    );
    assert_eq!(reply["versions"][&old[2]]["index"], 1);
    assert_eq!(reply["versions"][&old[2]]["count"], 2);
    let back = stored(&svc, &id);
    assert_eq!(back.messages(), original.messages());
    assert_eq!(
        back.updated_at(),
        edited.updated_at(),
        "updatedAt does not move"
    );
    assert_eq!(
        order(&svc),
        before_order,
        "the chat keeps its place in the list"
    );
    assert_eq!(every_id(&back), all, "nothing lost");
    // The old replies' "What was sent" still rebuilds exactly on their own path.
    let rebuilt = svc.request_body(&id, &old[5]).unwrap();
    assert_eq!(rebuilt["exact"], true, "{rebuilt}");
    // The edited version's reply is not shown now, so it has no record to show.
    let edited_reply = edited.messages()[3].id().to_owned();
    assert!(svc.request_body(&id, &edited_reply).is_err());

    // And forward again: the edited version with its reply.
    svc.switch_version(&id, &new_q).unwrap();
    let forward = stored(&svc, &id);
    assert_eq!(forward.messages(), edited.messages());
    assert_eq!(every_id(&forward), all);
    let rebuilt = svc.request_body(&id, &edited_reply).unwrap();
    assert_eq!(rebuilt["exact"], true, "{rebuilt}");
    // Switching to the shown version changes nothing.
    let file = svc.store().raw_bytes(&id).unwrap().unwrap();
    svc.switch_version(&id, &new_q).unwrap();
    assert_eq!(svc.store().raw_bytes(&id).unwrap().unwrap(), file);
    // A new message goes on the shown version.
    send(&svc, Some(&id), "Q3 on the new path");
    let body = fake.chat_bodies().pop().unwrap();
    assert_eq!(
        sent_texts(&body),
        [
            "Q1",
            "Reply 1",
            "Q2, changed",
            "Reply 4",
            "Q3 on the new path"
        ]
    );
}

#[test]
fn regenerating_repeatedly_keeps_every_reply_as_a_version() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let (start, first) = send(&svc, None, "Question");
    let id = start["chat"]["id"].as_str().unwrap().to_owned();
    let first_id = first["message"]["id"].as_str().unwrap().to_owned();

    let (start2, second) = regenerate(&svc, &id);
    assert_eq!(start2["replacedId"], first_id.as_str());
    let (_, third) = regenerate(&svc, &id);
    let third_id = third["message"]["id"].as_str().unwrap().to_owned();
    // Each regenerate sent only the question, never an earlier reply.
    for body in fake.chat_bodies() {
        assert_eq!(sent_texts(&body), ["Question"]);
    }
    let chat = stored(&svc, &id);
    assert_eq!(contents(&chat), ["Question", "Reply 3"]);
    assert_eq!(third["versions"][&third_id]["count"], 3);
    let versions = &third["versions"][&third_id];
    let ids: Vec<String> = versions["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    let second_id = second["message"]["id"].as_str().unwrap().to_owned();
    let mut expected = vec![first_id.clone(), second_id.clone(), third_id.clone()];
    expected.sort();
    let mut got = ids.clone();
    got.sort();
    assert_eq!(got, expected);
    assert_eq!(
        versions["index"].as_u64().unwrap() as usize,
        ids.iter().position(|i| *i == third_id).unwrap() + 1
    );

    // Each reply can be shown again.
    svc.switch_version(&id, &first_id).unwrap();
    assert_eq!(contents(&stored(&svc, &id)), ["Question", "Reply 1"]);
    svc.switch_version(&id, &second_id).unwrap();
    assert_eq!(contents(&stored(&svc, &id)), ["Question", "Reply 2"]);
    // Regenerating a version that was switched back to adds a fourth.
    let (_, fourth) = regenerate(&svc, &id);
    let fourth_id = fourth["message"]["id"].as_str().unwrap();
    assert_eq!(fourth["versions"][fourth_id]["count"], 4);
    let chat = stored(&svc, &id);
    assert_eq!(contents(&chat), ["Question", "Reply 4"]);
    assert_eq!(chat.branch_messages().len(), 3);
}

#[test]
fn editing_within_a_version_branches_again_and_every_version_is_reachable() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let (start, _) = send(&svc, None, "Q1");
    let id = start["chat"]["id"].as_str().unwrap().to_owned();
    let (q2, _) = send(&svc, Some(&id), "Q2");
    let q2 = q2["userMessage"]["id"].as_str().unwrap().to_owned();

    // Version B of Q2, continued with Q3, which is then edited too.
    let (q2b, _) = edit(&svc, &id, &q2, "Q2b");
    let q2b = q2b["userMessage"]["id"].as_str().unwrap().to_owned();
    let (q3, _) = send(&svc, Some(&id), "Q3");
    let q3 = q3["userMessage"]["id"].as_str().unwrap().to_owned();
    let (q3b, saved) = edit(&svc, &id, &q3, "Q3b");
    let q3b = q3b["userMessage"]["id"].as_str().unwrap().to_owned();
    assert_eq!(saved["versions"][&q2b]["count"], 2);
    assert_eq!(saved["versions"][&q3b]["count"], 2);
    assert_eq!(
        contents(&stored(&svc, &id)),
        ["Q1", "Reply 1", "Q2b", "Reply 3", "Q3b", "Reply 5"]
    );
    // A third version of Q2.
    let (q2c, _) = edit(&svc, &id, &q2b, "Q2c");
    let q2c = q2c["userMessage"]["id"].as_str().unwrap().to_owned();
    let chat = stored(&svc, &id);
    assert_eq!(contents(&chat), ["Q1", "Reply 1", "Q2c", "Reply 6"]);
    let versions = versions_json(&chat);
    assert_eq!(versions[&q2c]["count"], 3);
    assert_eq!(versions[&q2c]["index"], 3);
    let all = every_id(&chat);
    assert_eq!(all.len(), 2 + 2 + 2 + 2 + 2 + 2, "six pairs, nothing lost");

    // Back to version B: it comes back with the last thing shown in it (Q3b).
    svc.switch_version(&id, &q2b).unwrap();
    let chat = stored(&svc, &id);
    assert_eq!(
        contents(&chat),
        ["Q1", "Reply 1", "Q2b", "Reply 3", "Q3b", "Reply 5"]
    );
    let versions = versions_json(&chat);
    assert_eq!(versions[&q2b]["index"], 2);
    assert_eq!(versions[&q3b]["index"], 2);
    // Inside it, the older Q3.
    svc.switch_version(&id, &q3).unwrap();
    assert_eq!(
        contents(&stored(&svc, &id)),
        ["Q1", "Reply 1", "Q2b", "Reply 3", "Q3", "Reply 4"]
    );
    // The original Q2.
    svc.switch_version(&id, &q2).unwrap();
    let chat = stored(&svc, &id);
    assert_eq!(contents(&chat), ["Q1", "Reply 1", "Q2", "Reply 2"]);
    assert_eq!(every_id(&chat), all);
    // Q3b is not reachable from here without switching Q2 first.
    assert_eq!(
        svc.switch_version(&id, &q3b),
        Err("That version belongs to a part of the chat that isn't shown".to_owned())
    );
    assert_eq!(every_id(&stored(&svc, &id)), all);
}

#[test]
fn summaries_apply_only_while_the_messages_they_cover_are_shown() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let (id, original) = three_turns(&svc);
    let old = ids_of(&original);
    // Summarise the first turn.
    svc.summary_save(&id, &old[0], &old[1], "FIRST TURN SUMMARY", "qwen3:8b")
        .unwrap();
    let estimate = svc.estimate(Some(&id), "qwen3:8b", "", &[]).unwrap();
    assert_eq!(estimate["excluded"], 2);

    // Regenerating the last reply keeps the summary of the first turn.
    regenerate(&svc, &id);
    let text = fake.chat_bodies().pop().unwrap()["messages"].to_string();
    assert!(text.contains("FIRST TURN SUMMARY") && !text.contains("\"Q1\""));

    // Editing the first question: the summary covers a version no longer shown, so it does
    // not apply and the new question is sent as written.
    let (_, saved) = edit(&svc, &id, &old[0], "Q1, changed");
    let body = fake.chat_bodies().pop().unwrap();
    assert_eq!(sent_texts(&body), ["Q1, changed"]);
    assert_eq!(saved["message"]["request"]["summaries"], json!([]));
    let estimate = svc.estimate(Some(&id), "qwen3:8b", "", &[]).unwrap();
    assert_eq!(estimate["excluded"], 0);
    assert_eq!(estimate["summaries"], json!([]));
    // The summary itself is kept (it belongs to the other version).
    assert!(stored(&svc, &id).get("summaries").is_some());

    // Switching back makes it apply again.
    svc.switch_version(&id, &old[0]).unwrap();
    let estimate = svc.estimate(Some(&id), "qwen3:8b", "", &[]).unwrap();
    assert_eq!(estimate["excluded"], 2);
    send(&svc, Some(&id), "Q4");
    let text = fake.chat_bodies().pop().unwrap()["messages"].to_string();
    assert!(text.contains("FIRST TURN SUMMARY") && !text.contains("\"Q1\""));
}

#[test]
fn trash_and_restore_keep_every_version_byte_for_byte() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let (id, original) = three_turns(&svc);
    edit(&svc, &id, original.messages()[2].id(), "Q2, changed");
    regenerate(&svc, &id);
    let before = svc.store().raw_bytes(&id).unwrap().unwrap();
    let versions = svc.get(&id).unwrap()["versions"].clone();
    assert_eq!(versions.as_object().unwrap().len(), 2);

    assert_eq!(svc.delete(&id), Ok(true));
    let items = svc.trash().list();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].messages, 4, "the trash counts the messages shown");
    assert_eq!(svc.list(None).unwrap().len(), 0);
    svc.trash()
        .restore(svc.store(), svc.uploads(), &items[0].id)
        .unwrap();
    assert_eq!(svc.store().raw_bytes(&id).unwrap().unwrap(), before);
    assert_eq!(svc.get(&id).unwrap()["versions"], versions);
    assert_eq!(svc.list(None).unwrap().len(), 1);
}

#[test]
fn the_json_export_is_local_v1_with_the_shown_conversation_in_messages() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let (id, original) = three_turns(&svc);
    edit(&svc, &id, original.messages()[4].id(), "Q3, changed");
    let export = svc.export(&id, "json", None).unwrap();
    let bytes = std::fs::read(export["path"].as_str().unwrap()).unwrap();
    assert_eq!(bytes, svc.store().raw_bytes(&id).unwrap().unwrap());
    // LOCAL v1 reads it: `messages` is the conversation shown, and the other version rides
    // along under a key LOCAL keeps as it is.
    let decoded = local_v1::decode_chat(&bytes).unwrap();
    assert_eq!(decoded.read_only_reason(), None);
    assert_eq!(
        contents(&decoded),
        ["Q1", "Reply 1", "Q2", "Reply 2", "Q3, changed", "Reply 4"]
    );
    assert_eq!(decoded.to_json_string().as_bytes(), &bytes[..]);
    let text = String::from_utf8(bytes).unwrap();
    let plain: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(plain["version"], 1);
    assert_eq!(plain["messages"].as_array().unwrap().len(), 6);
    assert_eq!(plain[BRANCHES].as_array().unwrap().len(), 2);
    assert_eq!(plain[BRANCHES][0]["parent"], original.messages()[3].id());
    assert_eq!(plain[BRANCHES][0]["message"]["content"], "Q3");
}

#[test]
fn switching_is_refused_while_busy_for_read_only_chats_and_for_bad_ids() {
    let hold = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fake = numbered_fake(hold.clone());
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let (start, first) = send(&svc, None, "Question");
    let id = start["chat"]["id"].as_str().unwrap().to_owned();
    let first_id = first["message"]["id"].as_str().unwrap().to_owned();
    regenerate(&svc, &id);

    assert_eq!(
        svc.switch_version("../x", &first_id),
        Err("Invalid chat id".to_owned())
    );
    assert_eq!(
        svc.switch_version(&id, "nothex"),
        Err("Invalid message id".to_owned())
    );
    assert_eq!(
        svc.switch_version(&id, &new_message_id()),
        Err("That version is no longer in this chat".to_owned())
    );
    assert_eq!(
        svc.switch_version(&new_chat_id(), &first_id),
        Err(NOT_FOUND.to_owned())
    );

    // While a reply is being written: refused, nothing changes.
    hold.store(true, Ordering::SeqCst);
    let (sink, rx) = channel();
    svc.send(Some(&id), "Another", "qwen3:8b", sink).unwrap();
    let bytes = svc.store().raw_bytes(&id).unwrap().unwrap();
    assert_eq!(svc.switch_version(&id, &first_id), Err(BUSY.to_owned()));
    assert_eq!(svc.store().raw_bytes(&id).unwrap().unwrap(), bytes);
    until_saved(&rx);
    hold.store(false, Ordering::SeqCst);
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while svc.is_busy(&id) {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(Duration::from_millis(10));
    }

    // A chat from a newer Observatory is never changed.
    let text = String::from_utf8(svc.store().raw_bytes(&id).unwrap().unwrap())
        .unwrap()
        .replacen("\"version\": 1", "\"version\": 7", 1);
    let file = svc.store().dir().join(format!("{id}.json"));
    std::fs::write(&file, &text).unwrap();
    let reason = svc.switch_version(&id, &first_id).unwrap_err();
    assert!(reason.contains("newer"), "{reason}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    let (sink, _rx) = channel();
    let user_id = stored(&svc, &id).messages()[0].id().to_owned();
    assert!(
        svc.edit(&id, &user_id, "Changed", "qwen3:8b", sink)
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    assert!(svc.get(&id).unwrap()["readOnly"].is_string());
}

#[test]
fn a_chat_without_versions_reads_and_saves_exactly_as_before() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let (start, _) = send(&svc, None, "Question");
    let id = start["chat"]["id"].as_str().unwrap().to_owned();
    let text = String::from_utf8(svc.store().raw_bytes(&id).unwrap().unwrap()).unwrap();
    assert!(
        !text.contains(BRANCHES),
        "no key until a message gets a version"
    );
    assert_eq!(svc.get(&id).unwrap()["versions"], json!({}));
    assert_eq!(start["versions"], json!({}));
}

#[test]
fn a_reply_kept_by_an_unfinished_regenerate_is_offered_and_can_be_shown_again() {
    // S6a review: regenerate moved the old reply aside, then the app closed before a new one
    // was saved. The old reply must not become unreachable.
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let (start, saved) = send(&svc, None, "Question");
    let id = start["chat"]["id"].as_str().unwrap().to_owned();
    let user_id = start["userMessage"]["id"].as_str().unwrap().to_owned();
    let reply_id = saved["message"]["id"].as_str().unwrap().to_owned();
    // What regenerate saves before the model answers (see `regenerate`).
    svc.store()
        .update(&id, |c| {
            c.fork_at(1).unwrap();
            true
        })
        .unwrap();
    let got = svc.get(&id).unwrap();
    assert_eq!(got["chat"]["messages"].as_array().unwrap().len(), 1);
    assert_eq!(
        got["versions"]["end"],
        json!({ "after": user_id, "ids": [reply_id] })
    );
    let back = svc.switch_version(&id, &reply_id).unwrap();
    assert_eq!(back["chat"]["messages"][1]["id"], json!(reply_id));
    assert_eq!(back["versions"], json!({}));
    assert!(back["chat"].get(BRANCHES).is_none());
}

#[test]
fn damaged_versions_are_set_aside_with_a_notice_and_editing_still_works() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let (start, _) = send(&svc, None, "Question");
    let id = start["chat"]["id"].as_str().unwrap().to_owned();
    let user_id = start["userMessage"]["id"].as_str().unwrap().to_owned();
    svc.store()
        .update(&id, |c| {
            c.set(BRANCHES, "damaged by hand");
            true
        })
        .unwrap();
    let got = svc.get(&id).unwrap();
    assert_eq!(
        got["versionsNotice"],
        json!(observatory_chats::VERSIONS_UNREADABLE)
    );
    // The edit is not refused: the damaged value is set aside untouched, then versions work.
    let (_, saved) = edit(&svc, &id, &user_id, "Question, edited");
    assert_eq!(saved["message"]["content"], json!("Reply 2"));
    let chat = stored(&svc, &id);
    assert_eq!(
        chat.get(observatory_chats::BRANCHES_DAMAGED)
            .and_then(|v| v.as_str()),
        Some("damaged by hand")
    );
    assert_eq!(
        chat.branch_count(),
        2,
        "the old question and reply are a version"
    );
    let got = svc.get(&id).unwrap();
    assert_eq!(
        got["versionsNotice"],
        json!(observatory_chats::VERSIONS_SET_ASIDE)
    );
    assert_eq!(got["versions"].as_object().unwrap().len(), 1);
    // A chat without damage has no notice.
    let (other, _) = send(&svc, None, "Another");
    let other = other["chat"]["id"].as_str().unwrap().to_owned();
    assert!(svc.get(&other).unwrap().get("versionsNotice").is_none());
}

// ---- S15: Try again on any reply, and showing any branch --------------------------------------

#[test]
fn try_again_on_an_earlier_reply_keeps_everything_after_it_as_a_branch() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let (start, _) = send(&svc, None, "First question");
    let id = start["chat"]["id"].as_str().unwrap().to_owned();
    send(&svc, Some(&id), "Second question");
    let before = stored(&svc, &id);
    let first_reply = before.messages()[1].id().to_owned();
    let (sink, rx) = channel();
    let start = svc
        .try_again(
            &id,
            Some(&first_reply),
            "qwen3:8b",
            &switch::Resend::default(),
            sink,
        )
        .unwrap();
    until_saved(&rx);
    assert_eq!(start["replacedId"], json!(first_reply));
    let chat = stored(&svc, &id);
    assert_eq!(contents(&chat), ["First question", "Reply 3"]);
    assert_eq!(
        chat.branch_count(),
        3,
        "the old reply and the turn after it"
    );
    // Only the conversation shown is sent: the first question, nothing of the other branch.
    let bodies = fake.chat_bodies();
    let sent = bodies.last().unwrap()["messages"].to_string();
    assert!(sent.contains("First question"));
    for other in ["Second question", "Reply 1", "Reply 2"] {
        assert!(!sent.contains(other), "{other} was sent: {sent}");
    }
    // The tree reaches the end of the other branch in one step, and nothing was lost.
    let last = before.messages()[3].id().to_owned();
    svc.show_branch(&id, &last).unwrap();
    assert_eq!(contents(&stored(&svc, &id)), contents(&before));
    // A question, a hidden reply or an unknown one can't be answered again.
    for wrong in [
        before.messages()[0].id().to_owned(),
        ids_of(&chat)[1].clone(),
        new_message_id(),
    ] {
        let refused = svc.try_again(
            &id,
            Some(&wrong),
            "qwen3:8b",
            &switch::Resend::default(),
            Box::new(|_| {}),
        );
        assert_eq!(refused.unwrap_err(), REPLY_GONE);
    }
    assert_eq!(contents(&stored(&svc, &id)), contents(&before));
}

#[test]
fn the_tree_names_each_branch_and_the_export_gets_its_messages() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let long = format!("A question {}", "that goes on ".repeat(20));
    let (start, _) = send(&svc, None, &long);
    let id = start["chat"]["id"].as_str().unwrap().to_owned();
    let one = svc.branches(&id, false).unwrap();
    assert_eq!(one["rows"].as_array().unwrap().len(), 1);
    assert_eq!(one["rows"][0]["messages"], 2);
    let text = one["rows"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("A question that") && text.ends_with('…'));
    assert!(text.chars().count() <= 81, "{text}");
    regenerate(&svc, &id);
    let rows = svc.branches(&id, false).unwrap()["rows"].clone();
    let row = |i: usize, key: &str| rows[i][key].clone();
    assert_eq!(rows.as_array().unwrap().len(), 3);
    assert_eq!(row(1, "text"), "Reply 1");
    assert_eq!((row(1, "index"), row(1, "count")), (json!(1), json!(2)));
    assert_eq!(
        (row(1, "shown"), row(2, "shown")),
        (json!(false), json!(true))
    );
    assert_eq!((row(2, "parent"), row(2, "depth")), (json!(0), json!(1)));
    assert!(rows[1].get("content").is_none());
    let full = svc.branches(&id, true).unwrap();
    assert_eq!(full["rows"][1]["content"][0]["content"], "Reply 1");
}

/// A chat file as Observatory wrote it before this stage (S1a) opens, saves and branches
/// without losing a byte of what it held.
#[test]
fn a_chat_from_an_older_build_branches_and_switches_back_losslessly() {
    let fixture = include_str!("../fixtures/pre_s1a_chat.json");
    let original = Chat::parse(fixture).unwrap();
    assert!(original.get(BRANCHES).is_none());
    assert!(original.versions().is_empty());
    let text = original.to_json_string();
    let mut chat = original.clone();
    let last = chat.messages().last().unwrap().id().to_owned();
    let at = chat.messages().len() - 1;
    chat.fork_at(at).unwrap();
    chat.messages_mut().push(Message::assistant(AssistantReply {
        id: new_message_id(),
        content: "Another answer".to_owned(),
        created_at: observatory_chats::now_iso(),
        ..AssistantReply::default()
    }));
    // Saved and read again with the version in it, then shown again.
    let mut back = Chat::parse(&chat.to_json_string()).unwrap();
    back.show_message(&last).unwrap();
    assert_eq!(back.messages(), original.messages());
    assert_eq!(back.branch_count(), 1);
    // Without the added version it is the same file.
    back.remove(BRANCHES);
    assert_eq!(back.to_json_string(), text);
}
