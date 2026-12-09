//! Smart import from LOCAL (S3, owner decision D11): only what changed comes in, nothing is
//! ever destroyed, and repeating an import creates nothing new.
//!
//! Each LOCAL chat is compared with Observatory's chat of the same id, and with any separate
//! copy an earlier import made of it (found by its `importedFrom.id`):
//!
//! | LOCAL's chat compared with ours | What happens |
//! |---|---|
//! | no chat with its id, and no copy | **new**: copied byte for byte (same id) |
//! | the same messages (or ours has all of LOCAL's and more) | **identical**: skipped |
//! | ours is a prefix of LOCAL's (LOCAL has newer messages) | **append**: LOCAL's newer messages are added, after checking the shared part is identical |
//! | the histories differ | **copy**: imported as a separate chat, "<title> (from LOCAL)", with a new id |
//! | LOCAL's file can't be read (or ours can't) | **damaged**: left alone |
//!
//! Messages are compared as whole JSON objects (id, role, text, time, attachments…). An
//! appended chat and a copy record where they came from as Observatory's own additive key
//! `importedFrom: { app: "LOCAL", id, fingerprint: "sha256:…", at }`, so the next import finds
//! a copy by its source id, and a copy that already matches LOCAL counts as identical. A new
//! chat needs no key: it keeps LOCAL's id and bytes.
//!
//! A copy gets its own copies of the files its messages attach (new upload ids, belonging to
//! the copy), so deleting either chat never takes the other's attachments.

use observatory_chats::{Chat, JsonValue, Message};

/// What happens to one LOCAL chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    New,
    Identical(String),
    /// Add LOCAL's messages from index `from` onwards to chat `target` (the same id, or an
    /// earlier copy).
    Append {
        target: String,
        from: usize,
    },
    Copy,
    Damaged(String),
}

/// The message without its attachments' ids (a copy's files have their own ids).
fn without_attachment_ids(m: &Message) -> JsonValue {
    let mut o = m.fields().clone();
    if let Some(JsonValue::Array(list)) = o.get("attachments").cloned() {
        let list: Vec<JsonValue> = list
            .into_iter()
            .map(|mut a| {
                if let Some(ao) = a.as_object_mut() {
                    ao.remove("id");
                }
                a
            })
            .collect();
        o.insert("attachments", list);
    }
    JsonValue::Object(o)
}

/// Whether two messages are the same. For a copy (`copy`), the attachments' ids are not
/// compared: the copy's files were given new ids when it was made.
fn same(a: &Message, b: &Message, copy: bool) -> bool {
    a.fields() == b.fields() || (copy && without_attachment_ids(a) == without_attachment_ids(b))
}

/// Whether `a` is the start of `b` (or all of it), comparing as for a copy when `copy` is set.
pub fn is_prefix_by(a: &[Message], b: &[Message], copy: bool) -> bool {
    a.len() <= b.len() && a.iter().zip(b).all(|(x, y)| same(x, y, copy))
}

/// The `importedFrom` key's source id and fingerprint, if the chat has one.
pub fn provenance(chat: &Chat) -> Option<(String, String)> {
    let o = chat.get("importedFrom")?.as_object()?;
    Some((
        o.get("id")?.as_str()?.to_owned(),
        o.get("fingerprint")
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
            .to_owned(),
    ))
}

/// Compares one of ours with LOCAL's: `Some(action)` when it decides.
fn against(local: &Chat, ours: &Chat, fingerprint: &str, is_copy: bool) -> Option<Action> {
    let l = local.messages();
    let o = ours.messages();
    if is_copy && provenance(ours).is_some_and(|(_, fp)| fp == fingerprint) {
        return Some(Action::Identical(format!(
            "Imported before as “{}”: nothing new",
            ours.title()
        )));
    }
    if is_prefix_by(l, o, is_copy) {
        return Some(Action::Identical(if l.len() == o.len() {
            if is_copy {
                format!("Imported before as “{}”: nothing new", ours.title())
            } else {
                "Already here: the same messages".to_owned()
            }
        } else {
            "Observatory's copy already has every message LOCAL has, and more".to_owned()
        }));
    }
    if is_prefix_by(o, l, is_copy) {
        if ours.read_only_reason().is_some() {
            return Some(Action::Damaged(
                "Observatory's copy is from a newer version, so nothing is added to it".to_owned(),
            ));
        }
        return Some(Action::Append {
            target: ours.id().to_owned(),
            from: o.len(),
        });
    }
    None
}

/// Decides what happens to `local` (LOCAL's chat, its file's `fingerprint`), given our chat with
/// the same id (`here`) and the copies an earlier import made of it.
pub fn classify(local: &Chat, here: Option<&Chat>, copies: &[Chat], fingerprint: &str) -> Action {
    if let Some(ours) = here
        && let Some(action) = against(local, ours, fingerprint, false)
    {
        return action;
    }
    for copy in copies {
        if let Some(action) = against(local, copy, fingerprint, true) {
            return action;
        }
    }
    if here.is_none() && copies.is_empty() {
        return Action::New;
    }
    if local.read_only_reason().is_some() {
        return Action::Damaged(
            "LOCAL's chat is from a newer format and differs from the one here, so it is left alone"
                .to_owned(),
        );
    }
    Action::Copy
}

/// The upload ids the messages from `from` onwards attach.
pub fn attached_ids(chat: &Chat, from: usize) -> Vec<String> {
    let mut ids = Vec::new();
    for m in chat.messages().iter().skip(from) {
        for a in m.attachments() {
            if let Some(id) = a
                .as_object()
                .and_then(|o| o.get("id"))
                .and_then(JsonValue::as_str)
                && observatory_chats::is_upload_id(id)
                && !ids.iter().any(|x| x == id)
            {
                ids.push(id.to_owned());
            }
        }
    }
    ids
}

/// The `importedFrom` value.
pub fn provenance_value(source_id: &str, fingerprint: &str, at: &str) -> JsonValue {
    let mut o = observatory_chats::JsonObject::new();
    o.insert("app", "LOCAL");
    o.insert("id", source_id);
    o.insert("fingerprint", fingerprint);
    o.insert("at", at);
    JsonValue::Object(o)
}

/// LOCAL's chat as a separate copy: a new id, "(from LOCAL)" after the title, attachments
/// renamed by `renamed` (old upload id → the copy's), and `importedFrom`.
pub fn make_copy(
    local: &Chat,
    new_id: &str,
    renamed: &[(String, String)],
    fingerprint: &str,
    at: &str,
) -> Result<Chat, String> {
    // `Chat::set` never changes an id (the id names the file), so the copy is rebuilt from its
    // JSON with the new one, in the same key order.
    let mut value = local.to_value();
    if let Some(o) = value.as_object_mut() {
        o.insert("id", new_id);
    }
    let mut copy = Chat::from_value(value)?;
    copy.set_title(&format!("{} (from LOCAL)", local.title()));
    rename_attachments(copy.messages_mut(), renamed);
    copy.set(
        "importedFrom",
        provenance_value(local.id(), fingerprint, at),
    );
    Ok(copy)
}

/// Points the messages' attachments at new upload ids (old id → new id in `renamed`).
pub fn rename_attachments(messages: &mut [Message], renamed: &[(String, String)]) {
    for m in messages {
        if m.attachments().is_empty() {
            continue;
        }
        let list: Vec<JsonValue> = m
            .attachments()
            .iter()
            .map(|a| {
                let mut a = a.clone();
                if let Some(o) = a.as_object_mut()
                    && let Some(old) = o.get("id").and_then(JsonValue::as_str).map(str::to_owned)
                    && let Some((_, new)) = renamed.iter().find(|(o, _)| *o == old)
                {
                    o.insert("id", new.as_str());
                }
                a
            })
            .collect();
        m.set("attachments", list);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, messages: &[(&str, &str)]) -> Chat {
        let list: Vec<String> = messages
            .iter()
            .map(|(mid, text)| {
                format!("{{\"id\":\"{mid}\",\"role\":\"user\",\"content\":\"{text}\",\"createdAt\":\"2026-01-01T00:00:00.000Z\"}}")
            })
            .collect();
        Chat::parse(&format!(
            "{{\"version\":1,\"id\":\"{id}\",\"title\":\"T\",\"messages\":[{}]}}",
            list.join(",")
        ))
        .unwrap()
    }

    const ID: &str = "a1a1a1a1a1a1a1a1a1a1a1a1";
    const COPY: &str = "c0c0c0c0c0c0c0c0c0c0c0c0";

    #[test]
    fn each_case_is_decided_as_d11_says() {
        let l = chat(ID, &[("m1", "a"), ("m2", "b")]);
        assert_eq!(classify(&l, None, &[], "fp"), Action::New);
        assert!(matches!(
            classify(&l, Some(&l.clone()), &[], "fp"),
            Action::Identical(_)
        ));
        let shorter = chat(ID, &[("m1", "a")]);
        assert_eq!(
            classify(&l, Some(&shorter), &[], "fp"),
            Action::Append {
                target: ID.into(),
                from: 1
            }
        );
        // Ours has more: nothing to import.
        assert!(
            matches!(classify(&shorter, Some(&l), &[], "fp"), Action::Identical(r) if r.contains("and more"))
        );
        let diverged = chat(ID, &[("m1", "a"), ("m9", "z")]);
        assert_eq!(classify(&l, Some(&diverged), &[], "fp"), Action::Copy);
        // A changed message text is a divergence, not an append.
        let edited = chat(ID, &[("m1", "A")]);
        assert_eq!(classify(&l, Some(&edited), &[], "fp"), Action::Copy);
    }

    #[test]
    fn an_earlier_copy_is_recognised_and_never_duplicated() {
        let l = chat(ID, &[("m1", "a"), ("m2", "b")]);
        let diverged = chat(ID, &[("m1", "a"), ("m9", "z")]);
        let copy = make_copy(&l, COPY, &[], "fp1", "2026-12-09T00:00:00.000Z").unwrap();
        assert_eq!(copy.id(), COPY);
        assert_eq!(copy.title(), "T (from LOCAL)");
        assert_eq!(provenance(&copy), Some((ID.into(), "fp1".into())));
        // The same LOCAL again: the copy matches, so nothing is imported.
        assert!(matches!(
            classify(&l, Some(&diverged), std::slice::from_ref(&copy), "fp1"),
            Action::Identical(_)
        ));
        // LOCAL went on: the new messages go to the copy.
        let more = chat(ID, &[("m1", "a"), ("m2", "b"), ("m3", "c")]);
        assert_eq!(
            classify(&more, Some(&diverged), std::slice::from_ref(&copy), "fp2"),
            Action::Append {
                target: COPY.into(),
                from: 2
            }
        );
        // Our chat was deleted but the copy is here: still no duplicate.
        assert!(matches!(
            classify(&l, None, std::slice::from_ref(&copy), "fp1"),
            Action::Identical(_)
        ));
    }

    #[test]
    fn a_copy_renames_its_attachments_and_keeps_everything_else() {
        let l = Chat::parse(&format!(
            "{{\"version\":1,\"id\":\"{ID}\",\"title\":\"T\",\"extra\":7,\"messages\":[{{\"id\":\"m1\",\"role\":\"user\",\"content\":\"x\",\"attachments\":[{{\"id\":\"d4d4d4d4d4d4d4d4d4d4d4d4\",\"name\":\"n\"}}]}}]}}"
        ))
        .unwrap();
        assert_eq!(
            attached_ids(&l, 0),
            vec!["d4d4d4d4d4d4d4d4d4d4d4d4".to_owned()]
        );
        assert!(attached_ids(&l, 1).is_empty());
        let copy = make_copy(
            &l,
            COPY,
            &[(
                "d4d4d4d4d4d4d4d4d4d4d4d4".into(),
                "e5e5e5e5e5e5e5e5e5e5e5e5".into(),
            )],
            "fp",
            "t",
        )
        .unwrap();
        assert_eq!(
            attached_ids(&copy, 0),
            vec!["e5e5e5e5e5e5e5e5e5e5e5e5".to_owned()]
        );
        assert_eq!(copy.get("extra"), l.get("extra"));
        assert_eq!(copy.get("version"), l.get("version"), "still LOCAL v1");
    }
}
