//! The shortcut rules, and the setting and the system kept in step (the system is faked).

use super::*;
use crate::test_support::TempDir;

#[derive(Default)]
struct Desk {
    held: Vec<String>,
    /// What other programs hold.
    taken: Vec<String>,
    calls: Vec<String>,
    unsupported: Option<&'static str>,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Desk>>);

impl Registrar for Fake {
    fn unsupported(&self) -> Option<&'static str> {
        self.0.lock().unwrap().unsupported
    }
    fn register(&self, shortcut: &Shortcut) -> Result<(), Refusal> {
        let mut desk = self.0.lock().unwrap();
        let name = shortcut.to_string();
        desk.calls.push(format!("+{name}"));
        if desk.taken.contains(&name) {
            return Err(Refusal::Taken);
        }
        assert!(!desk.held.contains(&name), "registered twice");
        desk.held.push(name);
        Ok(())
    }
    fn unregister(&self, shortcut: &Shortcut) -> Result<(), String> {
        let mut desk = self.0.lock().unwrap();
        let name = shortcut.to_string();
        desk.calls.push(format!("-{name}"));
        desk.held.retain(|h| *h != name);
        Ok(())
    }
}

fn quick(dir: &TempDir, desk: &Fake) -> QuickAsk {
    QuickAsk::new(
        Arc::new(SettingsStore::open(&dir.0).unwrap()),
        Box::new(desk.clone()),
    )
}

fn held(desk: &Fake) -> Vec<String> {
    desk.0.lock().unwrap().held.clone()
}

#[test]
fn nothing_is_registered_until_quick_ask_is_turned_on() {
    let (dir, desk) = (TempDir::new(), Fake::default());
    let q = quick(&dir, &desk);
    q.start();
    q.set_shortcut("Ctrl+Shift+Space").unwrap();
    assert!(desk.0.lock().unwrap().calls.is_empty());
    assert_eq!(q.status().unwrap()["on"], false);

    q.set_on(true).unwrap();
    assert_eq!(held(&desk), ["Ctrl+Shift+Space"]);
    assert_eq!(q.status().unwrap()["registered"], true);
    q.set_on(false).unwrap();
    assert!(held(&desk).is_empty());
    assert!(!q.is_on());

    // The next start registers it only when it was left on.
    let desk = Fake::default();
    quick(&dir, &desk).start();
    assert!(desk.0.lock().unwrap().calls.is_empty());
    q.set_on(true).unwrap();
    let desk = Fake::default();
    quick(&dir, &desk).start();
    assert_eq!(held(&desk), ["Ctrl+Shift+Space"]);
}

#[test]
fn a_held_shortcut_is_reported_and_the_old_one_kept() {
    let (dir, desk) = (TempDir::new(), Fake::default());
    desk.0.lock().unwrap().taken = vec!["Ctrl+Alt+J".into()];
    let q = quick(&dir, &desk);
    q.set_on(true).unwrap();
    let error = q.set_shortcut("ctrl+alt+j").unwrap_err();
    assert!(
        error.contains("Another program already uses Ctrl+Alt+J"),
        "{error}"
    );
    assert_eq!(held(&desk), ["Ctrl+Alt+Space"], "still works");
    assert_eq!(q.status().unwrap()["shortcut"], "Ctrl+Alt+Space");

    // A free one replaces it, registered before the old one goes.
    q.set_shortcut("Ctrl+Alt+K").unwrap();
    assert_eq!(held(&desk), ["Ctrl+Alt+K"]);
    let calls = desk.0.lock().unwrap().calls.clone();
    assert_eq!(calls[calls.len() - 2..], ["+Ctrl+Alt+K", "-Ctrl+Alt+Space"]);
}

#[test]
fn a_shortcut_taken_at_start_leaves_quick_ask_on_and_can_be_tried_again() {
    let (dir, desk) = (TempDir::new(), Fake::default());
    desk.0.lock().unwrap().taken = vec![shortcut::DEFAULT.into()];
    let q = quick(&dir, &desk);
    q.set_on(true).unwrap();
    let status = q.status().unwrap();
    assert_eq!(
        (&status["on"], &status["registered"]),
        (&json!(true), &json!(false))
    );
    assert!(
        status["problem"]
            .as_str()
            .unwrap()
            .contains("Another program")
    );

    desk.0.lock().unwrap().taken.clear();
    q.set_on(true).unwrap();
    let status = q.status().unwrap();
    assert_eq!(status["registered"], true);
    assert_eq!(status["problem"], Value::Null);
}

#[test]
fn no_shortcut_is_a_choice() {
    let (dir, desk) = (TempDir::new(), Fake::default());
    let q = quick(&dir, &desk);
    q.set_on(true).unwrap();
    q.set_shortcut("").unwrap();
    assert!(held(&desk).is_empty());
    let status = q.status().unwrap();
    assert_eq!(
        (&status["on"], &status["shortcut"]),
        (&json!(true), &json!(""))
    );
    assert_eq!(status["problem"], Value::Null);
}

#[test]
fn a_desktop_without_global_shortcuts_says_so_and_registers_nothing() {
    let (dir, desk) = (TempDir::new(), Fake::default());
    desk.0.lock().unwrap().unsupported = Some("Not on this desktop.");
    let q = quick(&dir, &desk);
    q.set_on(true).unwrap();
    q.set_shortcut("Ctrl+Alt+K").unwrap();
    assert!(desk.0.lock().unwrap().calls.is_empty());
    let status = q.status().unwrap();
    assert_eq!(status["on"], true, "the box still opens from the menus");
    assert_eq!(status["unsupported"], "Not on this desktop.");
}

#[test]
fn a_setting_that_cannot_be_saved_changes_nothing() {
    let (dir, desk) = (TempDir::new(), Fake::default());
    let q = quick(&dir, &desk);
    q.set_on(true).unwrap();
    // A newer version's settings file is never written over.
    std::fs::write(
        dir.0.join("settings.json"),
        r#"{"version":99,"quickAsk":{"on":true}}"#,
    )
    .unwrap();
    assert!(q.set_shortcut("Ctrl+Alt+K").is_err());
    assert_eq!(held(&desk), ["Ctrl+Alt+Space"]);
}

#[test]
fn only_sensible_combinations_are_allowed_and_each_has_one_spelling() {
    for (text, name) in [
        ("Ctrl+Alt+Space", "Ctrl+Alt+Space"),
        ("shift + CONTROL + k", "Ctrl+Shift+K"),
        ("alt+shift+7", "Alt+Shift+7"),
        ("Ctrl+F9", "Ctrl+F9"),
        ("alt+f1", "Alt+F1"),
        ("ctrl+shift+pageup", "Ctrl+Shift+PageUp"),
    ] {
        assert_eq!(Shortcut::parse(text).unwrap().to_string(), name);
    }
    for text in [
        "",
        "Space",
        "A",
        "Enter",
        "Ctrl+Enter",
        "Ctrl+C",
        "Alt+Tab",
        "Alt+Space",
        "Alt+F4",
        "F9",
        "Shift+F9",
        "Shift+A",
        "Ctrl+Alt+Delete",
        "Ctrl+Alt+Escape",
        "Ctrl+Shift",
        "Ctrl+Alt+F12",
        "Win+Space",
        "Super+Alt+K",
        "Ctrl+Ctrl+K",
        "Ctrl+Alt+K+J",
        "Ctrl+K+Alt",
        "Ctrl+Alt+é",
        "Ctrl+Alt+",
        "+",
        "Ctrl+Shift+O",
        "Ctrl+Shift+F",
        "Ctrl+Shift+S",
        "Ctrl+Alt+MediaPlay",
    ] {
        assert!(Shortcut::parse(text).is_err(), "{text} is allowed");
    }
    assert!(Shortcut::parse(&"Ctrl+".repeat(1000)).is_err());
}

#[test]
fn shortcuts_most_programs_use_are_refused_with_the_reason() {
    for text in [
        "Ctrl+Shift+C",
        "ctrl+shift+v",
        "Ctrl+Shift+T",
        "Ctrl+F4",
        "Ctrl+Shift+Left",
        "Ctrl+F5",
    ] {
        let error = Shortcut::parse(text).unwrap_err();
        assert!(error.contains("many programs"), "{text}: {error}");
        assert!(error.contains("Choose another"), "{error}");
    }
}

/// The list the page's shortcut help shows; a new one there must be refused here too.
#[test]
fn observatorys_own_shortcuts_are_refused() {
    let list = include_str!("../../../ui/js/settings/interfacefmt.js");
    let mut found = 0;
    for name in list
        .split('\'')
        .filter(|s| s.starts_with("Ctrl+Shift+") && s.len() == 12)
    {
        found += 1;
        assert!(Shortcut::parse(name).is_err(), "{name}");
    }
    assert!(found >= 3);
}

/// The system layer must understand every spelling this module produces.
#[test]
fn every_allowed_key_is_known_to_the_plugin() {
    let keys = ('A'..='Z')
        .chain('0'..='9')
        .map(String::from)
        .chain((1..=11).map(|n| format!("F{n}")))
        .chain(
            [
                "Space", "Insert", "Home", "End", "PageUp", "PageDown", "Up", "Down", "Left",
                "Right", "Pause",
            ]
            .map(str::to_owned),
        );
    for key in keys {
        let text = format!("Alt+Shift+{key}");
        if text == "Alt+Shift+F4" {
            continue;
        }
        let name = Shortcut::parse(&text).unwrap().to_string();
        assert!(system::readable(&name), "{name}");
    }
}

#[test]
fn a_damaged_setting_counts_as_the_default_and_never_as_on() {
    let read = |text: &str| {
        let dir = TempDir::new();
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("settings.json"), text).unwrap();
        prefs(&SettingsStore::open(&dir.0).unwrap().get().unwrap())
    };
    for text in [
        r"{}",
        r#"{"quickAsk": 5}"#,
        r#"{"quickAsk": {"on": "yes", "shortcut": 3}}"#,
        r#"{"quickAsk": {"shortcut": "Enter"}}"#,
    ] {
        let p = read(text);
        assert!(!p.on, "{text}");
        assert_eq!(p.shortcut.unwrap().to_string(), shortcut::DEFAULT);
    }
}
