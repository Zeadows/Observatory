//! The LOCAL v1 layer (D12): byte-exact round trips, unknown fields kept, the byte-order mark,
//! and the version guard (a newer file is never rewritten by any store action).

use super::*;
use crate::tests::{NEW_CHAT_FIXTURE, TempDir, chat_text, full_fixture, put};
use crate::{ChatError, ChatStore, Message, SettingsStore, UploadStore};
use std::fs;

const ID: &str = "a1b2c3d4e5f60718293a4b5c";

/// A settings file as LOCAL writes it, plus keys this build does not know at both levels.
const SETTINGS_FIXTURE: &str = r#"{
  "version": 1,
  "theme": "dark",
  "systemPrompt": "Be brief.\nAlways.",
  "showReasoning": true,
  "model": "gemma:8k",
  "perModel": {
    "gemma:8k": {
      "think": true,
      "options": {
        "num_ctx": 8192,
        "temperature": 0.7
      },
      "futurePref": [
        1,
        2
      ]
    }
  },
  "mode": "developer",
  "allowedFolders": [
    "C:\\Users\\x\\Notes"
  ],
  "maxLookups": 12,
  "skills": {
    "enabled": true,
    "off": [
      "tone"
    ],
    "offGroups": []
  },
  "askBeforeLookup": true,
  "futureTopLevel": {
    "nested": {
      "deep": null
    }
  }
}"#;

/// An upload description as LOCAL's `uploads.js` writes it, plus an unknown key.
const UPLOAD_FIXTURE: &str = r#"{
  "version": 1,
  "id": "0123456789abcdef01234567",
  "name": "notes.txt",
  "kind": "text",
  "format": "text",
  "mime": "text/plain",
  "size": 5,
  "text": "hello",
  "truncated": false,
  "pages": null,
  "width": null,
  "height": null,
  "createdAt": "2026-12-01T09:00:00.000Z",
  "chatId": null,
  "futureField": "kept"
}"#;

fn with_bom(text: &str) -> Vec<u8> {
    let mut bytes = b"\xEF\xBB\xBF".to_vec();
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

#[test]
fn chat_files_round_trip_byte_for_byte() {
    for text in [NEW_CHAT_FIXTURE.to_owned(), full_fixture()] {
        let chat = decode_chat(text.as_bytes()).unwrap();
        assert_eq!(encode_chat(&chat), text);
    }
}

#[test]
fn settings_and_upload_files_round_trip_byte_for_byte() {
    for text in [SETTINGS_FIXTURE, UPLOAD_FIXTURE] {
        let value = decode_json(text.as_bytes()).unwrap();
        assert_eq!(encode_json(&value), text);
    }
}

#[test]
fn a_byte_order_mark_is_read_and_never_written() {
    let text = full_fixture();
    let chat = decode_chat(&with_bom(&text)).unwrap();
    assert_eq!(chat.title(), "Lighthouses");
    assert_eq!(encode_chat(&chat), text, "written back without the mark");
    let value = decode_json(&with_bom(SETTINGS_FIXTURE)).unwrap();
    assert_eq!(encode_json(&value), SETTINGS_FIXTURE);
    // Only a leading mark is dropped; bad bytes still read as U+FFFD, as Node does.
    assert_eq!(file_text(b"\xEF\xBB\xBFa\xFFb"), "a\u{FFFD}b");
    assert_eq!(file_text(b"ab"), "ab");
}

#[test]
fn a_chat_with_a_byte_order_mark_is_listed_and_opens() {
    let tmp = TempDir::new("bomchat");
    let store = ChatStore::open(tmp.path()).unwrap();
    fs::write(
        store.dir().join(format!("{ID}.json")),
        with_bom(&chat_text(ID, "2026-12-01T00:00:00.000Z", "Marked")),
    )
    .unwrap();
    assert_eq!(store.list().unwrap()[0].title, "Marked");
    assert!(store.damaged().unwrap().is_empty());
    assert_eq!(store.get(ID).unwrap().unwrap().title(), "Marked");
}

#[test]
fn unknown_fields_survive_every_store_action() {
    let tmp = TempDir::new("unknownall");
    let store = ChatStore::open(tmp.path()).unwrap();
    let text = full_fixture();
    put(store.dir(), ID, &text);
    store.set_pinned(ID, true).unwrap();
    store.set_pinned(ID, false).unwrap();
    assert_eq!(
        fs::read_to_string(store.dir().join(format!("{ID}.json"))).unwrap(),
        text,
        "pin then unpin gives the same bytes"
    );
    store.rename(ID, "Renamed").unwrap();
    store
        .append_message(ID, Message::user("more", Vec::new()))
        .unwrap();
    let chat = store.get(ID).unwrap().unwrap();
    assert_eq!(chat.get("folder").and_then(JsonValue::as_str), Some("Work"));
    assert!(chat.get("tags").is_some() && chat.get("meta").is_some());
    let first = &chat.messages()[0];
    assert_eq!(
        first.get("futureFlag").map(JsonValue::to_pretty_string),
        Some("{\n  \"1\": \"one\",\n  \"2\": \"two\",\n  \"b\": 1\n}".to_owned())
    );
    assert!(chat.messages()[1].get("skillCost").is_some());
}

#[test]
fn unknown_settings_keys_survive_a_save() {
    let tmp = TempDir::new("unknownsettings");
    let store = SettingsStore::open(tmp.path()).unwrap();
    fs::write(store.file(), SETTINGS_FIXTURE).unwrap();
    store.update(|s| s.set("theme", "dark")).unwrap();
    // Nothing changed, so the bytes are the same; the unknown keys are where they were.
    assert_eq!(fs::read_to_string(store.file()).unwrap(), SETTINGS_FIXTURE);
    store.update(|s| s.set("theme", "light")).unwrap();
    let saved = fs::read_to_string(store.file()).unwrap();
    assert_eq!(saved, SETTINGS_FIXTURE.replace("\"dark\"", "\"light\""));
}

#[test]
fn versions_this_build_knows_and_does_not() {
    let check = |v: Option<JsonValue>| check_version(v.as_ref(), 1, "chat");
    assert_eq!(check(None), VersionCheck::Known);
    assert_eq!(check(Some(JsonValue::Null)), VersionCheck::Known);
    assert_eq!(check(Some(JsonValue::from(1u64))), VersionCheck::Known);
    assert_eq!(check(Some(JsonValue::from(0u64))), VersionCheck::Known);
    let VersionCheck::ReadOnly(why) = check(Some(JsonValue::from(2u64))) else {
        panic!("v2 must be read-only");
    };
    assert!(
        why.contains("newer version") && why.contains("format 2"),
        "{why}"
    );
    for odd in [
        JsonValue::from("2"),
        JsonValue::from(1.5),
        JsonValue::from(-1.0),
    ] {
        assert!(
            matches!(check(Some(odd.clone())), VersionCheck::ReadOnly(_)),
            "{odd:?}"
        );
    }
}

/// A chat from a newer Observatory: a v2 file with a structure this build does not know.
fn newer_chat_text() -> String {
    format!(
        "{{\n  \"version\": 2,\n  \"id\": \"{ID}\",\n  \"title\": \"From the future\",\n  \"titleSetByUser\": false,\n  \"model\": \"m\",\n  \"createdAt\": \"2026-01-01T00:00:00.000Z\",\n  \"updatedAt\": \"2026-01-02T00:00:00.000Z\",\n  \"messages\": [\n    {{\n      \"id\": \"0123456789abcdef\",\n      \"role\": \"user\",\n      \"parts\": [\n        {{\n          \"type\": \"text\",\n          \"text\": \"hi\"\n        }}\n      ]\n    }}\n  ],\n  \"branches\": {{}}\n}}"
    )
}

#[test]
fn a_newer_chat_is_listed_read_only_and_never_rewritten() {
    let tmp = TempDir::new("newerchat");
    let store = ChatStore::open(tmp.path()).unwrap();
    let text = newer_chat_text();
    put(store.dir(), ID, &text);
    let file = store.dir().join(format!("{ID}.json"));

    let list = store.list().unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].read_only);
    assert!(store.damaged().unwrap().is_empty(), "newer is not damaged");
    let chat = store.get(ID).unwrap().unwrap();
    assert!(chat.read_only_reason().unwrap().contains("newer version"));

    let refused = |r: crate::Result<Option<crate::Chat>>| {
        let e = r.unwrap_err();
        assert!(matches!(e, ChatError::ReadOnly { .. }), "{e}");
    };
    refused(store.set_pinned(ID, true));
    refused(store.rename(ID, "x"));
    refused(store.append_message(ID, Message::user("x", Vec::new())));
    refused(store.update_last_message(ID, |m| m.set_content("x")));
    // Refused before the change runs: the closure never sees the chat.
    let mut ran = false;
    refused(store.update(ID, |_| {
        ran = true;
        false
    }));
    assert!(!ran, "the change must not run on a read-only chat");
    assert_eq!(fs::read_to_string(&file).unwrap(), text, "byte-identical");

    // Import copies a newer chat as it is (a copy, not a rewrite).
    let source = TempDir::new("newersrc");
    let other = "b1b2c3d4e5f60718293a4b5c";
    put(source.path(), other, &text.replace(ID, other));
    let report = store.import_from(source.path()).unwrap();
    assert_eq!(report.imported, vec![other.to_owned()]);
    assert_eq!(
        fs::read_to_string(store.dir().join(format!("{other}.json"))).unwrap(),
        text.replace(ID, other)
    );
}

#[test]
fn giving_an_upload_back_restores_its_bytes() {
    let tmp = TempDir::new("unmark");
    let uploads = UploadStore::open(tmp.path()).unwrap();
    let id = "0123456789abcdef01234567";
    let meta = uploads.dir().join(format!("{id}.json"));
    fs::write(&meta, UPLOAD_FIXTURE).unwrap();
    fs::write(uploads.dir().join(format!("{id}.txt")), "hello").unwrap();
    assert!(matches!(
        uploads.mark_sent(id, ID).unwrap(),
        crate::SentMark::Marked(_)
    ));
    // Only the chat it was given to can give it back.
    assert!(!uploads.unmark_sent(id, "ffffffffffffffffffffffff").unwrap());
    assert!(uploads.unmark_sent(id, ID).unwrap());
    assert_eq!(fs::read_to_string(&meta).unwrap(), UPLOAD_FIXTURE);
    assert!(
        !uploads.unmark_sent(id, ID).unwrap(),
        "nothing left to undo"
    );
    assert!(!uploads.unmark_sent("aaaaaaaaaaaaaaaaaaaaaaaa", ID).unwrap());
}

#[test]
fn a_newer_upload_description_is_never_rewritten() {
    let tmp = TempDir::new("newerupload");
    let uploads = UploadStore::open(tmp.path()).unwrap();
    let id = "0123456789abcdef01234567";
    let text = UPLOAD_FIXTURE.replace("\"version\": 1", "\"version\": 3");
    fs::write(uploads.dir().join(format!("{id}.json")), &text).unwrap();
    fs::write(uploads.dir().join(format!("{id}.txt")), "hello").unwrap();
    let e = uploads.mark_sent(id, ID).unwrap_err();
    assert!(matches!(e, ChatError::ReadOnly { .. }), "{e}");
    assert_eq!(
        fs::read_to_string(uploads.dir().join(format!("{id}.json"))).unwrap(),
        text
    );
}

/// S5 (D15): a chat with owner-made summaries, as Observatory writes it. `summaries` is an
/// additive top-level key; a summary entry may carry keys a later build adds.
const SUMMARISED_FIXTURE: &str = r#"{
  "version": 1,
  "id": "a1b2c3d4e5f60718293a4b5c",
  "title": "Summarised",
  "titleSetByUser": false,
  "model": "m",
  "createdAt": "2026-12-09T10:00:00.000Z",
  "updatedAt": "2026-12-09T10:05:00.000Z",
  "messages": [
    {
      "id": "0123456789abcdef",
      "role": "user",
      "content": "First question – with a dash",
      "createdAt": "2026-12-09T10:00:01.000Z"
    },
    {
      "id": "fedcba9876543210",
      "role": "assistant",
      "content": "First answer",
      "createdAt": "2026-12-09T10:00:02.000Z"
    }
  ],
  "summaries": [
    {
      "id": "00112233445566ff",
      "firstId": "0123456789abcdef",
      "lastId": "fedcba9876543210",
      "ids": [
        "0123456789abcdef",
        "fedcba9876543210"
      ],
      "text": "- They asked once.\n- \"Quoted\" and\ttabbed.",
      "model": "m",
      "createdAt": "2026-12-09T10:05:00.000Z",
      "chars": 41,
      "futureSummaryKey": {
        "kept": [
          1,
          2.5
        ]
      }
    }
  ],
  "futureTopLevel": true
}"#;

#[test]
fn a_chat_with_summaries_round_trips_byte_for_byte_and_keeps_unknown_keys() {
    // Through the LOCAL v1 layer directly.
    let chat = decode_chat(SUMMARISED_FIXTURE.as_bytes()).unwrap();
    assert_eq!(encode_chat(&chat), SUMMARISED_FIXTURE);
    // Through the store: an unrelated change keeps every summary byte, and undoing it gives
    // the same file back.
    let tmp = TempDir::new("summaries");
    let store = ChatStore::open(tmp.path()).unwrap();
    put(store.dir(), ID, SUMMARISED_FIXTURE);
    store.set_pinned(ID, true).unwrap().unwrap();
    let pinned = fs::read_to_string(store.dir().join(format!("{ID}.json"))).unwrap();
    let start = SUMMARISED_FIXTURE.find("  \"summaries\"").unwrap();
    let end = SUMMARISED_FIXTURE.find("  \"futureTopLevel\"").unwrap();
    let block = &SUMMARISED_FIXTURE[start..end];
    assert!(
        pinned.contains(block),
        "pinning changed the summaries block"
    );
    assert!(pinned.contains("\"futureTopLevel\": true"));
    store.set_pinned(ID, false).unwrap().unwrap();
    assert_eq!(
        store.raw_bytes(ID).unwrap().unwrap(),
        SUMMARISED_FIXTURE.as_bytes()
    );
    // A new message after the summarised ones: the summaries entry is untouched.
    let updated = store
        .update(ID, |c| {
            c.messages_mut().push(Message::user("Next", Vec::new()));
            true
        })
        .unwrap()
        .unwrap();
    let text = fs::read_to_string(store.dir().join(format!("{ID}.json"))).unwrap();
    assert!(
        text.contains(block),
        "a new message changed the summaries block"
    );
    assert_eq!(encode_chat(&updated), text);
    assert_eq!(encode_chat(&decode_chat(text.as_bytes()).unwrap()), text);
}
