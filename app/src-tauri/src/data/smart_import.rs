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
//!
//! **Versions (S6a).** A chat here may keep earlier versions of messages under `branches`
//! (edits and regenerations). LOCAL's chat is compared with every path through them, not only
//! the conversation shown:
//! - LOCAL's messages are one of those paths, or the start of one: **identical** ("already here
//!   as another version"). This is what happens after the owner edits or regenerates an
//!   imported chat here: importing again must not make a copy of the old version.
//! - Ours (the conversation shown) is the start of LOCAL's: **append**, as before.
//! - LOCAL continued from a version that is not shown: **copy**, as for any other divergence.
//!   Adding LOCAL's new messages to a hidden version would put them where the owner can't see
//!   them; a visible copy is clearer, and its `importedFrom` keeps the next import from
//!   copying it again.
//!
//! A LOCAL file that itself carries `branches` (a chat exported from Observatory) keeps them:
//! a new chat is copied byte for byte, and a copy renames the files its versions attach too.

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
    // S6a: one of our hidden versions (a path through `branches`) already has LOCAL's messages.
    if !is_prefix_by(l, o, is_copy) && ours.has_path_starting_with(l, |a, b| same(a, b, is_copy)) {
        return Some(Action::Identical(if is_copy {
            format!(
                "Imported before as “{}”: already there as another version",
                ours.title()
            )
        } else {
            "Already here as another version of this chat (it was edited or regenerated here)"
                .to_owned()
        }));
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

/// The upload ids the messages from `from` onwards attach. From the start (`from` 0) this
/// includes the versions not shown (S6a), since the whole chat comes in.
pub fn attached_ids(chat: &Chat, from: usize) -> Vec<String> {
    let mut ids = Vec::new();
    let versions = if from == 0 {
        chat.branch_messages()
    } else {
        Vec::new()
    };
    for m in chat.messages().iter().skip(from).chain(versions.iter()) {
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
    // S6a: the versions not shown attach files too.
    copy.map_branch_messages(|m| rename_attachments(std::slice::from_mut(m), renamed));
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

    /// Ours after the owner edited `at` here: the old message and what followed it become a
    /// version, and `text` is shown in its place.
    fn edited_here(l: &Chat, at: usize, mid: &str, text: &str) -> Chat {
        let mut ours = l.clone();
        ours.fork_at(at).unwrap();
        let shown = chat(ID, &[(mid, text)]);
        ours.messages_mut().push(shown.messages()[0].clone());
        ours
    }

    #[test]
    fn s6a_an_old_version_here_is_never_imported_again() {
        let l = chat(ID, &[("m1", "a"), ("m2", "b")]);
        // The owner edited the second message here after importing: LOCAL's chat is now a
        // version that is not shown. Importing again skips it (no copy of the old version).
        let ours = edited_here(&l, 1, "n2", "B");
        assert_eq!(ours.branch_count(), 1);
        assert!(matches!(
            classify(&l, Some(&ours), &[], "fp"),
            Action::Identical(r) if r.contains("another version")
        ));
        // The start of a hidden version, too.
        let first = chat(ID, &[("m1", "a")]);
        assert!(matches!(
            classify(&first, Some(&ours), &[], "fp"),
            Action::Identical(_)
        ));
        // LOCAL went on from the shown one: appended as before.
        let mut on = ours.clone();
        on.messages_mut()
            .push(chat(ID, &[("m3", "c")]).messages()[0].clone());
        assert_eq!(
            classify(&on, Some(&ours), &[], "fp"),
            Action::Append {
                target: ID.into(),
                from: 2
            }
        );
        // LOCAL went on from the hidden version: a visible copy, once.
        let more = chat(ID, &[("m1", "a"), ("m2", "b"), ("m3", "c")]);
        assert_eq!(classify(&more, Some(&ours), &[], "fp2"), Action::Copy);
        let copy = make_copy(&more, COPY, &[], "fp2", "t").unwrap();
        assert!(matches!(
            classify(&more, Some(&ours), std::slice::from_ref(&copy), "fp2"),
            Action::Identical(_)
        ));
        // An edit in an earlier copy is recognised the same way.
        let copy_edited = {
            let mut c = copy.clone();
            c.fork_at(2).unwrap();
            c
        };
        assert!(matches!(
            classify(&more, Some(&ours), std::slice::from_ref(&copy_edited), "fp3"),
            Action::Identical(r) if r.contains("another version")
        ));
    }

    #[test]
    fn s6a_the_files_of_versions_not_shown_come_in_and_are_renamed_in_a_copy() {
        let old = "d4d4d4d4d4d4d4d4d4d4d4d4";
        let new = "e5e5e5e5e5e5e5e5e5e5e5e5";
        let l = Chat::parse(&format!(
            "{{\"version\":1,\"id\":\"{ID}\",\"title\":\"T\",\"messages\":[{{\"id\":\"m1\",\"role\":\"user\",\"content\":\"x\",\"attachments\":[{{\"id\":\"{old}\",\"name\":\"n\"}}]}}]}}"
        ))
        .unwrap();
        // Exported from Observatory after an edit: the file is attached only by the version
        // that is not shown.
        let exported = edited_here(&l, 0, "n1", "y");
        assert!(exported.messages()[0].attachments().is_empty());
        assert_eq!(attached_ids(&exported, 0), vec![old.to_owned()]);
        assert!(attached_ids(&exported, 1).is_empty());
        let copy = make_copy(&exported, COPY, &[(old.into(), new.into())], "fp", "t").unwrap();
        assert_eq!(attached_ids(&copy, 0), vec![new.to_owned()]);
        assert_eq!(copy.branch_count(), 1, "the version comes along");
    }
}
