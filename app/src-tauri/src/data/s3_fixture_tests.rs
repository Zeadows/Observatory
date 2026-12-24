//! A synthetic data folder for the S3 tests (never real data): every kind of state file, plus
//! the things a backup must leave out.

use crate::paths::AppPaths;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const CHAT1: &str = "a1a1a1a1a1a1a1a1a1a1a1a1";
pub const CHAT2: &str = "b2b2b2b2b2b2b2b2b2b2b2b2";
pub const UP1: &str = "d4d4d4d4d4d4d4d4d4d4d4d4";
pub const UP_UNSENT: &str = "e5e5e5e5e5e5e5e5e5e5e5e5";
pub const TRASHED: &str = "f6f6f6f6f6f6f6f6f6f6f6f6";
pub const TRASH_ENTRY: &str = "0a0a0a0a0a0a0a0a0a0a0a0a";
/// A knowledge collection (its passage file has the same id, which the store allows).
pub const COLLECTION: &str = "0b0b0b0b0b0b0b0b0b0b0b0b";
pub const WORKFLOW: &str = "0c0c0c0c0c0c0c0c0c0c0c0c";

/// A chat file as LOCAL writes it. `messages` are (id, text) user messages.
pub fn chat_text(id: &str, title: &str, messages: &[(&str, &str)]) -> String {
    let list: Vec<String> = messages
        .iter()
        .map(|(mid, text)| {
            format!(
                "    {{\n      \"id\": \"{mid}\",\n      \"role\": \"user\",\n      \"content\": \"{text}\",\n      \"createdAt\": \"2026-02-01T00:00:00.000Z\"\n    }}"
            )
        })
        .collect();
    let messages = if list.is_empty() {
        "[]".to_owned()
    } else {
        format!("[\n{}\n  ]", list.join(",\n"))
    };
    format!(
        "{{\n  \"version\": 1,\n  \"id\": \"{id}\",\n  \"title\": \"{title}\",\n  \"titleSetByUser\": false,\n  \
         \"model\": \"qwen3:8b\",\n  \"createdAt\": \"2026-02-01T00:00:00.000Z\",\n  \
         \"updatedAt\": \"2026-02-01T00:00:00.000Z\",\n  \"messages\": {messages}\n}}"
    )
}

/// An upload description as LOCAL writes it; `chat` is `null` or a quoted id.
pub fn upload_meta(id: &str, chat: &str) -> String {
    format!(
        "{{\n  \"version\": 1,\n  \"id\": \"{id}\",\n  \"name\": \"notes.txt\",\n  \"kind\": \"text\",\n  \
         \"format\": \"text\",\n  \"mime\": \"text/plain\",\n  \"size\": 5,\n  \"text\": \"hello\",\n  \
         \"truncated\": false,\n  \"pages\": null,\n  \"width\": null,\n  \"height\": null,\n  \
         \"createdAt\": \"2026-02-01T00:00:00.000Z\",\n  \"chatId\": {chat}\n}}"
    )
}

pub fn write(path: &Path, text: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// The store versions this build knows.
pub fn known() -> BTreeMap<String, u64> {
    crate::data::manifest::known()
}

/// Fills `<root>/data` and returns its paths.
pub fn data_folder(root: &Path) -> AppPaths {
    let paths = AppPaths::under(root.join("data"));
    let d = &paths.data;
    write(
        &d.join(format!("chats/{CHAT1}.json")),
        chat_text(CHAT1, "First", &[("m1", "hello")]),
    );
    write(
        &d.join(format!("chats/{CHAT2}.json")),
        chat_text(CHAT2, "Second", &[]),
    );
    write(&d.join("chats/damaged/old.json"), "{broken");
    write(
        &d.join(format!("uploads/{UP1}.json")),
        upload_meta(UP1, &format!("\"{CHAT1}\"")),
    );
    write(&d.join(format!("uploads/{UP1}.txt")), "hello");
    write(
        &d.join(format!("uploads/{UP_UNSENT}.json")),
        upload_meta(UP_UNSENT, "null"),
    );
    write(&d.join(format!("uploads/{UP_UNSENT}.txt")), "draft");
    write(
        &d.join("settings.json"),
        "{\n  \"version\": 1,\n  \"theme\": \"dark\"\n}",
    );
    write(
        &d.join("skills/writer/SKILL.md"),
        "---\nname: writer\n---\nWrite well.\n",
    );
    write(&d.join("skills-audit.jsonl"), "{\"event\":\"load\"}\n");
    write(
        &d.join(format!("trash/{TRASH_ENTRY}/entry.json")),
        format!(
            "{{\"format\":\"observatory-trash\",\"version\":1,\"chatId\":\"{TRASHED}\",\"title\":\"Old\",\"deletedAt\":\"2026-12-01T00:00:00.000Z\",\"messages\":0,\"uploads\":[]}}"
        ),
    );
    write(
        &d.join(format!("trash/{TRASH_ENTRY}/chat.json")),
        chat_text(TRASHED, "Old", &[]),
    );
    write(
        &d.join(format!("knowledge/{COLLECTION}/collection.json")),
        format!(
            "{{\"format\":\"observatory-knowledge-collection\",\"version\":1,\"id\":\"{COLLECTION}\",\"name\":\"Notes\",\"createdAt\":\"2026-12-01T00:00:00.000Z\",\"updatedAt\":\"2026-12-01T00:00:00.000Z\",\"sources\":[],\"files\":[]}}"
        ),
    );
    write(
        &d.join(format!("knowledge/{COLLECTION}/{COLLECTION}.json")),
        "{\"format\":\"observatory-knowledge-passages\",\"version\":1,\"model\":null,\"dims\":0,\"passages\":[],\"vectors\":null}",
    );
    write(
        &d.join(format!("workflows/{WORKFLOW}/workflow.json")),
        format!(
            "{{\"format\":\"observatory-workflow\",\"version\":1,\"id\":\"{WORKFLOW}\",\"name\":\"Mine\",\"createdAt\":\"2026-12-01T00:00:00.000Z\",\"updatedAt\":\"2026-12-01T00:00:00.000Z\",\"boxes\":[],\"wires\":[]}}"
        ),
    );
    write(
        &d.join("workflows/picks.json"),
        "{\"format\":\"observatory-workflow-picks\",\"version\":1,\"picks\":{}}",
    );
    write(&d.join("workflow-reviews.json"), "{}");
    write(
        &d.join("memory/about.json"),
        "{\"format\":\"observatory-memory\",\"version\":1,\"updatedAt\":\"2026-12-01T00:00:00.000Z\",\"memories\":[]}",
    );
    write(
        &d.join("observatory-data.json"),
        "{\"format\":\"observatory-data\",\"stores\":{\"chats\":1,\"settings\":1,\"uploads\":1,\"skills\":1,\"trash\":1}}",
    );
    // Not state: never in a backup.
    write(&d.join("logs/observatory.log"), "log line");
    write(&d.join("exports/First.md"), "# First");
    write(&d.join("observatory.lock"), "");
    write(&d.join("credentials.json"), "{\"token\":\"SECRET\"}");
    write(&d.join("backups/pre-import-x/manifest.json"), "{}");
    write(&d.join(format!("chats/{CHAT1}.json.0a1b2c3d.tmp")), "half");
    paths
}

/// Every file under `dir` with its bytes (relative, `/`-separated), skipping top-level names
/// in `skip`.
pub fn snapshot(dir: &Path, skip: &[&str]) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack: Vec<(PathBuf, String)> = vec![(dir.to_path_buf(), String::new())];
    while let Some((path, rel)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&path) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if rel.is_empty() && skip.contains(&name.as_str()) {
                continue;
            }
            let child = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if e.path().is_dir() {
                stack.push((e.path(), child));
            } else {
                out.insert(child, fs::read(e.path()).unwrap());
            }
        }
    }
    out
}

/// The state files only (what a backup holds), by the allow-list.
pub fn state(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    snapshot(dir, &[])
        .into_iter()
        .filter(|(rel, _)| crate::data::layout::check_rel_path(rel).is_ok())
        .collect()
}

/// Asserts two file maps are equal, naming the files that differ (not dumping their bytes).
#[track_caller]
pub fn same(got: &BTreeMap<String, Vec<u8>>, want: &BTreeMap<String, Vec<u8>>) {
    let differ: Vec<&String> = got
        .keys()
        .chain(want.keys())
        .filter(|k| got.get(*k) != want.get(*k))
        .collect();
    assert!(differ.is_empty(), "these files differ: {differ:?}");
}

/// Makes a directory junction `link` → `target` (Windows), as a link test needs.
#[cfg(windows)]
pub fn junction(link: &Path, target: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(made.status.success(), "mklink /J failed");
}
