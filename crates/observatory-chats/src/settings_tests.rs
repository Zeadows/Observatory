//! Settings tests: LOCAL's `tests/storage.test.js` and `tests/settings.test.js` storage cases,
//! plus the cleaning rules of `server/storage/settings.js`. Each test has its own folder.

use super::*;
use crate::chat::{AssistantReply, Message};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "observatory-settings-{name}-{}-{}-{:016x}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed),
            crate::ids::random_u64()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What LOCAL's `JSON.stringify(defaultSettings(), null, 2)` writes, by hand from settings.js.
const DEFAULT_SETTINGS_FILE: &str = r#"{
  "version": 1,
  "theme": "system",
  "systemPrompt": "",
  "showReasoning": false,
  "model": "",
  "perModel": {},
  "mode": "chat",
  "allowedFolders": [],
  "maxLookups": 20,
  "skills": {
    "enabled": true,
    "off": [],
    "offGroups": []
  }
}"#;

fn settings_from(text: &str) -> Settings {
    Settings::clean(&JsonValue::parse(text).unwrap())
}

fn skills(s: &Settings) -> &JsonObject {
    s.get("skills").unwrap().as_object().unwrap()
}

#[test]
fn defaults_like_local() {
    // LOCAL: settings.test.js "defaults" and storage.test.js "settings fall back to safe defaults".
    let dir = TempDir::new("defaults");
    let store = SettingsStore::open(dir.path()).unwrap();
    let s = store.get().unwrap();
    assert_eq!(s.model(), "");
    assert_eq!(s.theme(), "system");
    assert!(!s.show_reasoning());
    assert_eq!(s.per_model().len(), 0, "thinking off");
    assert!(!store.file().exists(), "reading never writes");
    let saved = store.update(|_| {}).unwrap();
    assert_eq!(
        fs::read_to_string(store.file()).unwrap(),
        DEFAULT_SETTINGS_FILE
    );
    assert_eq!(saved, Settings::default());
}

#[test]
fn saved_model_and_per_model_options_survive_unrelated_updates() {
    let dir = TempDir::new("saved-model");
    let store = SettingsStore::open(dir.path()).unwrap();
    let model = "example-org/Custom-Model:8k";
    let original = r#"{"version":1,"model":"example-org/Custom-Model:8k","perModel":{"example-org/Custom-Model:8k":{"think":true,"options":{"temperature":0.4}}}}"#;
    fs::write(store.file(), original).unwrap();

    let before = store.get().unwrap();
    assert_eq!(before.model(), model);
    assert_eq!(fs::read_to_string(store.file()).unwrap(), original);
    store.update(|s| s.set("theme", "dark")).unwrap();

    let after = store.get().unwrap();
    assert_eq!(after.model(), model);
    assert_eq!(after.per_model(), before.per_model());
    assert_eq!(after.theme(), "dark");
}

#[test]
fn invalid_values_fall_back_like_local() {
    // LOCAL: storage.test.js writes { theme: 42, perModel: [] }.
    let s = settings_from(r#"{"theme": 42, "perModel": []}"#);
    assert_eq!(s.theme(), "system");
    assert!(s.per_model().is_empty());
    // A wrong `typeof` falls back; the same `typeof` is kept even when the value is odd,
    // exactly as LOCAL's get() (it checks values only in its routes).
    let s = settings_from(
        r#"{"version": 3, "theme": "neon", "systemPrompt": 7, "showReasoning": "yes",
            "model": "x", "perModel": null, "mode": "dev", "allowedFolders": {},
            "maxLookups": 51, "skills": "on"}"#,
    );
    assert_eq!(s.get("version"), Some(&JsonValue::from(3u64)));
    assert_eq!(s.theme(), "neon");
    assert_eq!(s.system_prompt(), "");
    assert!(!s.show_reasoning());
    assert_eq!(s.model(), "x");
    assert!(s.per_model().is_empty());
    assert_eq!(s.mode(), "chat");
    assert!(s.allowed_folders().is_empty());
    assert_eq!(s.max_lookups(), 20);
    assert_eq!(
        s.get("skills").unwrap().to_pretty_string(),
        "{\n  \"enabled\": true,\n  \"off\": [],\n  \"offGroups\": []\n}"
    );
    for (n, want) in [
        ("0", 20),
        ("1", 1),
        ("50", 50),
        ("2.5", 20),
        ("12.0", 12),
        ("-3", 20),
    ] {
        let s = settings_from(&format!(r#"{{"maxLookups": {n}}}"#));
        assert_eq!(s.max_lookups(), want, "maxLookups {n}");
    }
    // Not an object at all (null, a list, text): LOCAL's `|| {}` and `in` give the defaults.
    for text in ["null", "[1,2]", "\"x\"", "7"] {
        assert_eq!(settings_from(text), Settings::default(), "{text}");
    }
}

#[test]
fn folders_and_skills_are_cleaned_like_local() {
    let long = "f".repeat(1000);
    let s = settings_from(&format!(
        r#"{{"mode": "developer", "allowedFolders": ["C:\\a", 5, "{long}", "D:\\b"], "maxLookups": 25,
            "skills": {{"enabled": 0, "off": ["python", "Python", "python", "a-b", "-x", 3], "offGroups": "coding", "extra": 1}}}}"#
    ));
    assert_eq!(s.mode(), "developer");
    assert_eq!(s.allowed_folders(), ["C:\\a", "D:\\b"]);
    assert_eq!(s.max_lookups(), 25);
    let sk = skills(&s);
    // `enabled !== false`: only a real false turns skills off; unknown keys inside are dropped.
    assert_eq!(sk.get("enabled"), Some(&JsonValue::Bool(true)));
    assert_eq!(
        sk.get("off").unwrap().to_pretty_string(),
        "[\n  \"python\",\n  \"a-b\"\n]"
    );
    assert_eq!(sk.get("offGroups"), Some(&JsonValue::Array(Vec::new())));
    assert_eq!(sk.len(), 3);
    let off = settings_from(r#"{"skills": {"enabled": false}}"#);
    assert_eq!(skills(&off).get("enabled"), Some(&JsonValue::Bool(false)));
    let many: Vec<String> = (0..600).map(|i| format!("\"s{i}\"")).collect();
    let s = settings_from(&format!(r#"{{"skills": {{"off": [{}]}}}}"#, many.join(",")));
    assert_eq!(
        skills(&s).get("off").unwrap().as_array().unwrap().len(),
        500
    );
    // A 41-character name is too long.
    let s = settings_from(&format!(
        r#"{{"skills": {{"off": ["{}"]}}}}"#,
        "a".repeat(41)
    ));
    assert!(
        skills(&s)
            .get("off")
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn model_prefs_read_like_resolve_model() {
    let s = settings_from(
        r#"{"perModel": {"a:1": {"think": true, "options": {"temperature": 0.5, "num_ctx": 4096}},
            "b:1": {"think": "yes", "options": [1]}, "c:1": 5}}"#,
    );
    let a = s.model_prefs("a:1");
    assert!(a.think);
    assert_eq!(
        JsonValue::Object(a.options).to_pretty_string(),
        "{\n  \"temperature\": 0.5,\n  \"num_ctx\": 4096\n}"
    );
    assert_eq!(
        s.model_prefs("b:1"),
        ModelPrefs::default(),
        "only true is on"
    );
    assert_eq!(s.model_prefs("c:1"), ModelPrefs::default());
    assert_eq!(s.model_prefs("missing"), ModelPrefs::default());
}

#[test]
fn unknown_keys_survive_a_save() {
    let dir = TempDir::new("unknown");
    let store = SettingsStore::open(dir.path()).unwrap();
    fs::write(
        store.file(),
        r#"{"future": {"x": 1}, "theme": "dark", "perModel": {"m:1": {"think": true, "mine": 2}}}"#,
    )
    .unwrap();
    let s = store.update(|s| s.set("showReasoning", true)).unwrap();
    assert_eq!(s.theme(), "dark");
    assert!(s.show_reasoning());
    let text = fs::read_to_string(store.file()).unwrap();
    let saved = JsonValue::parse(&text).unwrap();
    let keys: Vec<&str> = saved.as_object().unwrap().iter().map(|(k, _)| k).collect();
    let mut expected = SETTINGS_KEYS.to_vec();
    expected.push("future");
    assert_eq!(keys, expected, "LOCAL's keys in order, then unknown keys");
    assert!(
        text.contains("\"mine\": 2"),
        "unknown keys inside a model's choices stay"
    );
    // The page sees LOCAL's shape only.
    let public = s.public_value();
    assert_eq!(public.as_object().unwrap().len(), 10);
    assert!(public.as_object().unwrap().get("future").is_none());
}

#[test]
fn a_damaged_file_reads_as_defaults_and_is_set_aside() {
    let dir = TempDir::new("damaged");
    let store = SettingsStore::open(dir.path()).unwrap();
    fs::write(store.file(), "{ not json").unwrap();
    assert_eq!(store.get().unwrap(), Settings::default());
    store.update(|s| s.set("theme", "light")).unwrap();
    assert_eq!(store.get().unwrap().theme(), "light");
    // S1a: the copy is timestamped (settings.damaged-<time>.json) so no copy is overwritten.
    let copies = set_aside_copies(dir.path());
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert_eq!(
        fs::read_to_string(dir.path().join(&copies[0])).unwrap(),
        "{ not json"
    );
}

/// The `settings.damaged*.json` copies in `dir`, sorted.
fn set_aside_copies(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("settings.damaged"))
        .collect();
    names.sort();
    names
}

#[test]
fn a_byte_order_mark_is_accepted_and_the_values_are_kept() {
    let dir = TempDir::new("bom");
    let store = SettingsStore::open(dir.path()).unwrap();
    // What Windows PowerShell 5.1's `Set-Content -Encoding utf8` writes.
    let mut bytes = b"\xEF\xBB\xBF".to_vec();
    bytes
        .extend_from_slice(b"{\n  \"version\": 1,\n  \"theme\": \"dark\",\n  \"maxLookups\": 7\n}");
    fs::write(store.file(), &bytes).unwrap();
    let s = store.get().unwrap();
    assert_eq!(s.theme(), "dark");
    assert!(store.file_state().unwrap().is_fine());
    store.update(|s| s.set("showReasoning", true)).unwrap();
    let s = store.get().unwrap();
    assert_eq!(s.theme(), "dark", "the BOM file was not reset");
    assert!(
        set_aside_copies(dir.path()).is_empty(),
        "nothing to set aside"
    );
    assert!(!fs::read(store.file()).unwrap().starts_with(b"\xEF\xBB\xBF"));
}

#[test]
fn wrong_shape_files_are_copied_aside_byte_for_byte_before_any_reset() {
    for (i, text) in [
        "[1,2]",
        "null",
        "\"x\"",
        "{\"perModel\":[],\"allowedFolders\":7}",
        "{\"theme\": 3}",
        "{\"mode\": \"agent\", \"maxLookups\": 80}",
    ]
    .into_iter()
    .enumerate()
    {
        let dir = TempDir::new(&format!("shape{i}"));
        let store = SettingsStore::open(dir.path()).unwrap();
        fs::write(store.file(), text).unwrap();
        let state = store.file_state().unwrap();
        assert!(
            state.problem.as_deref().unwrap().contains("wrong kind"),
            "{text}: {state:?}"
        );
        store.update(|s| s.set("theme", "light")).unwrap();
        let copies = set_aside_copies(dir.path());
        assert_eq!(copies.len(), 1, "{text}: {copies:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join(&copies[0])).unwrap(),
            text,
            "the copy is byte-identical"
        );
        // Fixed now: the next save keeps no further copy.
        store.update(|s| s.set("theme", "dark")).unwrap();
        assert_eq!(set_aside_copies(dir.path()).len(), 1, "{text}");
        assert!(store.file_state().unwrap().problem.is_none());
    }
}

#[test]
fn two_damages_leave_two_copies() {
    let dir = TempDir::new("twice");
    let store = SettingsStore::open(dir.path()).unwrap();
    fs::write(store.file(), "{ first").unwrap();
    store.update(|s| s.set("theme", "light")).unwrap();
    fs::write(store.file(), "{ second").unwrap();
    store.update(|s| s.set("theme", "light")).unwrap();
    let copies = set_aside_copies(dir.path());
    assert_eq!(copies.len(), 2, "{copies:?}");
    let texts: Vec<String> = copies
        .iter()
        .map(|c| fs::read_to_string(dir.path().join(c)).unwrap())
        .collect();
    assert!(texts.contains(&"{ first".to_owned()));
    assert!(texts.contains(&"{ second".to_owned()));
    assert_eq!(store.file_state().unwrap().set_aside, copies);
}

#[test]
fn a_newer_settings_file_is_read_but_never_saved_over() {
    let dir = TempDir::new("newer");
    let store = SettingsStore::open(dir.path()).unwrap();
    let text = "{\n  \"version\": 2,\n  \"theme\": \"dark\",\n  \"perModel\": [\"new shape\"],\n  \"maxLookups\": 80,\n  \"mode\": \"agent\",\n  \"future\": {\"x\": 1}\n}";
    fs::write(store.file(), text).unwrap();
    assert_eq!(store.get().unwrap().theme(), "dark");
    let state = store.file_state().unwrap();
    assert!(
        state
            .read_only
            .as_deref()
            .unwrap()
            .contains("newer version"),
        "{state:?}"
    );
    let err = store.update(|s| s.set("theme", "light")).unwrap_err();
    assert!(matches!(err, ChatError::ReadOnly { .. }), "{err}");
    assert!(err.to_string().contains("read-only"));
    assert_eq!(fs::read_to_string(store.file()).unwrap(), text, "untouched");
    assert!(set_aside_copies(dir.path()).is_empty());
}

#[test]
fn concurrent_updates_all_land() {
    let dir = TempDir::new("concurrent");
    let store = Arc::new(SettingsStore::open(dir.path()).unwrap());
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let store = Arc::clone(&store);
            thread::spawn(move || {
                store
                    .update(|s| {
                        s.per_model_mut()
                            .insert(format!("m{i}:1"), JsonObject::new());
                    })
                    .unwrap();
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(store.get().unwrap().per_model().len(), 8);
}

#[test]
fn extra_stats_follow_locals_keys() {
    let mut stats = JsonObject::new();
    stats.insert("doneReason", "stop");
    let mut extra = JsonObject::new();
    extra.insert("timeToFirstTokenMs", 380u64);
    extra.insert("loadMs", 12u64);
    let m = Message::assistant(AssistantReply {
        stats: Some(stats),
        context_limit: Some(8192),
        extra_stats: extra.clone(),
        ..AssistantReply::default()
    });
    let names: Vec<&str> = m.stats().unwrap().iter().map(|(k, _)| k).collect();
    assert_eq!(
        names,
        ["doneReason", "contextLimit", "timeToFirstTokenMs", "loadMs"]
    );
    let none = Message::assistant(AssistantReply {
        extra_stats: extra,
        ..AssistantReply::default()
    });
    assert!(none.stats().is_none(), "no stats, no extras");
}

#[test]
fn observatory_keys_are_cleaned_and_kept_out_of_locals_shape() {
    // Defaults when nothing is saved.
    let s = Settings::default();
    assert!(!s.ask_before_lookup());
    let ui = s.interface();
    let pairs: Vec<(&str, String)> = ui.iter().map(|(k, v)| (k, v.to_pretty_string())).collect();
    assert_eq!(
        pairs,
        [
            ("textSize", "\"default\"".to_owned()),
            ("density", "\"comfortable\"".to_owned()),
            ("sendKey", "\"enter\"".to_owned()),
            ("sideChat", "\"closed\"".to_owned()),
            ("chatWidth", "\"comfortable\"".to_owned()),
            ("fontFamily", "\"default\"".to_owned()),
            ("lineSpacing", "\"default\"".to_owned()),
            ("sidebarSide", "\"left\"".to_owned()),
            ("sidebarStart", "\"remember\"".to_owned()),
            ("statusChip", "\"right\"".to_owned()),
            ("stripPlace", "\"top\"".to_owned()),
            ("motion", "\"system\"".to_owned()),
            ("composerHint", "true".to_owned()),
            ("monitorStrip", "false".to_owned()),
            ("showLabs", "true".to_owned()),
            ("labArena", "true".to_owned()),
            ("labBench", "true".to_owned()),
            ("labWorkflows", "true".to_owned()),
            ("renderMaths", "true".to_owned()),
            ("colourCode", "true".to_owned()),
            ("chipAttach", "true".to_owned()),
            ("chipThinking", "true".to_owned()),
            ("chipContext", "true".to_owned()),
            ("chipModel", "true".to_owned()),
            ("chipSideChat", "true".to_owned()),
            ("chipKnowledge", "true".to_owned()),
        ]
    );
    // Bad values fall back one by one; good ones are kept; unknown inner keys are dropped.
    let saved = JsonValue::parse(
        r#"{"askBeforeLookup": true, "interface": {"textSize": "huge", "density": "compact", "sendKey": "ctrl-enter", "composerHint": false, "renderMaths": false, "colourCode": "no", "other": 1}}"#,
    )
    .unwrap();
    let s = Settings::clean(&saved);
    assert!(s.ask_before_lookup());
    let ui = s.interface();
    let text = |k: &str| ui.get(k).and_then(JsonValue::as_str).map(str::to_owned);
    assert_eq!(text("textSize").as_deref(), Some("default"));
    assert_eq!(text("density").as_deref(), Some("compact"));
    assert_eq!(text("sendKey").as_deref(), Some("ctrl-enter"));
    assert_eq!(
        ui.get("composerHint").and_then(JsonValue::as_bool),
        Some(false)
    );
    // S11: a saved switch is kept; a value that is not true or false falls back to on.
    assert_eq!(
        ui.get("renderMaths").and_then(JsonValue::as_bool),
        Some(false)
    );
    assert_eq!(
        ui.get("colourCode").and_then(JsonValue::as_bool),
        Some(true)
    );
    assert!(ui.get("other").is_none());
    // LOCAL's shape leaves them out; the app's shape has them after LOCAL's keys.
    assert!(
        s.public_value()
            .as_object()
            .unwrap()
            .get("interface")
            .is_none()
    );
    let app = s.app_value();
    let keys: Vec<&str> = app.as_object().unwrap().iter().map(|(k, _)| k).collect();
    // Observatory's own keys follow LOCAL's ten, in this order (S8a added `localAi` to
    // `lastBackupAt`, S8b `updates`).
    assert_eq!(&keys[..SETTINGS_KEYS.len()], SETTINGS_KEYS);
    assert_eq!(
        &keys[SETTINGS_KEYS.len()..],
        [
            "askBeforeLookup",
            "interface",
            "localAi",
            "setup",
            "backupReminder",
            "lastBackupAt",
            "updates"
        ]
    );
    // A non-boolean ask switch is off.
    let s = Settings::clean(&JsonValue::parse(r#"{"askBeforeLookup": "yes"}"#).unwrap());
    assert!(!s.ask_before_lookup());
}

/// S12a: the side chat is closed by default (a saved "remember" from before reads as closed),
/// and the chat width is one of three, comfortable unless saved otherwise.
#[test]
fn s12a_side_chat_and_chat_width_are_cleaned() {
    let ui = |text: &str, key: &str| {
        Settings::clean(&JsonValue::parse(text).unwrap())
            .interface()
            .get(key)
            .and_then(JsonValue::as_str)
            .map(str::to_owned)
    };
    assert_eq!(ui("{}", "sideChat").as_deref(), Some("closed"));
    assert_eq!(
        ui(r#"{"interface": {"sideChat": "remember"}}"#, "sideChat").as_deref(),
        Some("closed")
    );
    assert_eq!(
        ui(r#"{"interface": {"sideChat": "open"}}"#, "sideChat").as_deref(),
        Some("open")
    );
    assert_eq!(ui("{}", "chatWidth").as_deref(), Some("comfortable"));
    for w in ["comfortable", "wide", "full"] {
        let text = format!(r#"{{"interface": {{"chatWidth": "{w}"}}}}"#);
        assert_eq!(ui(&text, "chatWidth").as_deref(), Some(w));
    }
    assert_eq!(
        ui(r#"{"interface": {"chatWidth": "huge"}}"#, "chatWidth").as_deref(),
        Some("comfortable")
    );
}

/// S10: the Monitor strip switch is off unless saved as true; the pop-out window's state is
/// cleaned value by value and never reaches the page's settings object.
#[test]
fn s10_monitor_strip_and_window_state_are_cleaned() {
    let strip = |text: &str| {
        Settings::clean(&JsonValue::parse(text).unwrap())
            .interface()
            .get("monitorStrip")
            .and_then(JsonValue::as_bool)
    };
    assert_eq!(strip("{}"), Some(false), "off by default");
    assert_eq!(
        strip(r#"{"interface": {"monitorStrip": true}}"#),
        Some(true)
    );
    assert_eq!(
        strip(r#"{"interface": {"monitorStrip": "yes"}}"#),
        Some(false)
    );
    assert_eq!(strip(r#"{"interface": {"monitorStrip": 1}}"#), Some(false));

    let window = |text: &str| {
        Settings::clean(&JsonValue::parse(text).unwrap())
            .monitor_window()
            .iter()
            .map(|(k, v)| format!("{k}={}", v.to_pretty_string()))
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(
        window("{}"),
        "alwaysOnTop=false x=null y=null width=null height=null"
    );
    assert_eq!(
        window(
            r#"{"monitorWindow": {"alwaysOnTop": true, "x": -1280, "y": 40, "width": 480, "height": 640, "extra": 1}}"#
        ),
        "alwaysOnTop=true x=-1280 y=40 width=480 height=640"
    );
    // Odd values fall back one by one: text, fractions, huge numbers, a non-object.
    assert_eq!(
        window(
            r#"{"monitorWindow": {"alwaysOnTop": "yes", "x": "10", "y": 1.5, "width": 1e9, "height": 300}}"#
        ),
        "alwaysOnTop=false x=null y=null width=null height=300"
    );
    assert_eq!(
        window(r#"{"monitorWindow": [1, 2]}"#),
        "alwaysOnTop=false x=null y=null width=null height=null"
    );
    // Kept in the file, never in the app's settings object.
    let s =
        Settings::clean(&JsonValue::parse(r#"{"monitorWindow": {"alwaysOnTop": true}}"#).unwrap());
    assert!(
        s.app_value()
            .as_object()
            .unwrap()
            .get(MONITOR_WINDOW)
            .is_none()
    );
    assert!(
        s.to_value()
            .as_object()
            .unwrap()
            .get(MONITOR_WINDOW)
            .is_some()
    );
}

/// S8a: the Local AI switches, the setup's progress and the backup reminder are cleaned
/// value by value, and LOCAL's shape never shows them.
#[test]
fn s8a_setup_local_ai_and_reminder_keys_are_cleaned() {
    let s = Settings::default();
    let ai = s.local_ai();
    assert_eq!(ai.get("startOnOpen"), Some(&JsonValue::Bool(false)));
    assert_eq!(ai.get("stopOnClose"), Some(&JsonValue::Bool(true)));
    assert_eq!(ai.get("allowUnsigned"), Some(&JsonValue::Bool(false)));
    assert_eq!(s.setup(), JsonValue::Null, "never started");
    assert_eq!(s.backup_reminder(), "off");
    assert_eq!(s.last_backup_at(), JsonValue::Null);

    let s = Settings::clean(
        &JsonValue::parse(
            r#"{"localAi": {"startOnOpen": true, "stopOnClose": "no", "x": 1},
                "setup": {"state": "done", "step": "nowhere", "path": "custom", "noticeDismissed": true, "y": 2},
                "backupReminder": "monthly", "lastBackupAt": "2026-12-09T14:32:05.123Z"}"#,
        )
        .unwrap(),
    );
    assert!(s.local_ai_flag("startOnOpen"));
    assert!(
        s.local_ai_flag("stopOnClose"),
        "a non-boolean keeps the default"
    );
    assert!(s.local_ai().get("x").is_none());
    let setup = s.setup().to_serde_json();
    assert_eq!(
        setup,
        serde_json::json!({"state": "done", "step": "welcome", "path": "custom", "noticeDismissed": true})
    );
    assert_eq!(s.backup_reminder(), "monthly");
    assert_eq!(
        s.last_backup_at().as_str(),
        Some("2026-12-09T14:32:05.123Z")
    );

    // The hand-written pre-seed for advanced owners.
    let skip = Settings::clean(&JsonValue::parse(r#"{"setup": "skip"}"#).unwrap());
    assert_eq!(skip.setup().as_str(), Some("skip"));
    // Anything else is "never started".
    for odd in [
        r#"{"setup": "SKIP"}"#,
        r#"{"setup": 1}"#,
        r#"{"setup": []}"#,
        r#"{"backupReminder": "daily", "lastBackupAt": "yesterday"}"#,
        r#"{"lastBackupAt": "2026-12-09T14:32:05Z<script>"}"#,
    ] {
        let s = Settings::clean(&JsonValue::parse(odd).unwrap());
        assert_eq!(s.setup(), JsonValue::Null, "{odd}");
        assert_eq!(s.backup_reminder(), "off", "{odd}");
        assert_eq!(s.last_backup_at(), JsonValue::Null, "{odd}");
    }
    // LOCAL's own shape is unchanged.
    let public = s.public_value();
    for key in ["localAi", "setup", "backupReminder", "lastBackupAt"] {
        assert!(public.as_object().unwrap().get(key).is_none(), "{key}");
    }
}

/// S8b: the update choices are cleaned value by value (an odd mode falls back to "ask"; only
/// `true` counts as disclosed), "Allow an unsigned Ollama" is off unless saved as `true`, and
/// LOCAL's shape never shows them.
#[test]
fn s8b_updates_and_allow_unsigned_are_cleaned() {
    let s = Settings::default();
    assert_eq!(s.update_mode(), "ask");
    assert_eq!(s.updates().get("disclosed"), Some(&JsonValue::Bool(false)));
    assert!(!s.local_ai_flag("allowUnsigned"));
    for (text, mode, disclosed) in [
        (
            r#"{"updates": {"mode": "off", "disclosed": true}}"#,
            "off",
            true,
        ),
        (r#"{"updates": {"mode": "download"}}"#, "download", false),
        (
            r#"{"updates": {"mode": "always", "disclosed": "yes"}}"#,
            "ask",
            false,
        ),
        (r#"{"updates": "off"}"#, "ask", false),
        (r#"{"updates": {"mode": 1, "x": 2}}"#, "ask", false),
    ] {
        let s = Settings::clean(&JsonValue::parse(text).unwrap());
        assert_eq!(s.update_mode(), mode, "{text}");
        let u = s.updates();
        assert_eq!(
            u.get("disclosed"),
            Some(&JsonValue::Bool(disclosed)),
            "{text}"
        );
        assert!(u.get("x").is_none());
        assert!(
            s.public_value()
                .as_object()
                .unwrap()
                .get("updates")
                .is_none()
        );
    }
    for (text, on) in [
        (r#"{"localAi": {"allowUnsigned": true}}"#, true),
        (r#"{"localAi": {"allowUnsigned": "true"}}"#, false),
        (r#"{"localAi": {"allowUnsigned": 1}}"#, false),
    ] {
        let s = Settings::clean(&JsonValue::parse(text).unwrap());
        assert_eq!(s.local_ai_flag("allowUnsigned"), on, "{text}");
    }
}
