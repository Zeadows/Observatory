use super::*;
use crate::test_support::TempDir;

fn model(name: &str, vram: Option<u64>) -> LoadedModel {
    LoadedModel {
        name: name.to_owned(),
        size: vram,
        size_vram: vram,
        context_length: None,
        expires_at: None,
    }
}

const GB: u64 = 1024 * 1024 * 1024;

#[test]
fn closing_the_window_ends_observatory_unless_it_was_asked_to_stay() {
    let off = Prefs::default();
    let on = Prefs {
        keep_running: true,
        told: true,
    };
    let new = Prefs {
        keep_running: true,
        told: false,
    };
    assert_eq!(closing(off, false, false), Closing::Ends);
    assert_eq!(closing(off, true, false), Closing::Ends);
    assert_eq!(closing(on, true, false), Closing::Hides);
    // No icon (the desktop has no tray): a hidden window could not be found again.
    assert_eq!(closing(on, false, false), Closing::Ends);
    // The first time it is explained, once: a page that never answers can't trap the window.
    assert_eq!(closing(new, true, false), Closing::Explains);
    assert_eq!(closing(new, true, true), Closing::Hides);
}

#[test]
fn it_is_off_until_turned_on_and_explained_again_after_being_off() {
    let dir = TempDir::new();
    let store = SettingsStore::open(&dir.0).unwrap();
    let now = || prefs(&store.get().unwrap());
    assert_eq!(now(), Prefs::default());
    save_keep_running(&store, true).unwrap();
    save_told(&store).unwrap();
    assert!(now().keep_running && now().told);
    save_keep_running(&store, false).unwrap();
    assert_eq!(now(), Prefs::default());
    save_keep_running(&store, true).unwrap();
    assert!(!now().told);
    store.update(|s| s.set(KEY, "yes")).unwrap();
    assert_eq!(now(), Prefs::default(), "a damaged value is off");
}

fn texts(view: &View) -> Vec<String> {
    entries(view)
        .into_iter()
        .map(|e| match e {
            Entry::Line => "-".to_owned(),
            Entry::Item {
                item,
                text,
                enabled,
                ticked,
            } => {
                assert_eq!(Item::from_id(item.id()), Some(item));
                let off = !enabled && item != Item::Status;
                format!(
                    "{text}{}{}",
                    if off { " [off]" } else { "" },
                    if ticked == Some(true) { " [x]" } else { "" }
                )
            }
        })
        .collect()
}

#[test]
fn the_menu_opens_asks_shows_and_quits() {
    let view = View {
        quick_ask: true,
        shortcut: Some("Ctrl+Alt+Space".into()),
        status: "No model loaded".into(),
        game_mode: Some(true),
    };
    assert_eq!(
        texts(&view),
        [
            "Open Observatory",
            "Quick ask (Ctrl+Alt+Space)",
            "-",
            "No model loaded",
            "Game mode [x]",
            "-",
            "Quit Observatory"
        ]
    );
    let view = View {
        status: NOT_ASKED.into(),
        ..View::default()
    };
    assert_eq!(
        texts(&view),
        [
            "Open Observatory",
            "Quick ask (off in Settings) [off]",
            "-",
            "Show what is loaded",
            "-",
            "Quit Observatory"
        ]
    );
    assert_eq!(Item::from_id("something-else"), None);
}

#[test]
fn the_status_line_says_what_is_loaded_and_never_an_old_reading() {
    assert_eq!(status_line(None, None), "Local AI is off");
    assert_eq!(status_line(Some(&[]), None), "No model loaded");
    assert_eq!(
        status_line(Some(&[model("qwen3:8b", Some(5 * GB))]), None),
        format!("qwen3:8b loaded · {} graphics memory", gb(5 * GB))
    );
    assert_eq!(
        status_line(
            Some(&[model("a", Some(GB)), model("b", Some(GB))]),
            Some((3 * GB, 8 * GB))
        ),
        format!(
            "2 models loaded · {} of {} graphics memory",
            gb(3 * GB),
            gb(8 * GB)
        )
    );
    // On the processor only: nothing to say about graphics memory.
    assert_eq!(
        status_line(Some(&[model("a&b", Some(0))]), None),
        "a&&b loaded"
    );
    let long = status_line(Some(&[model(&"m".repeat(200), None)]), None);
    assert!(long.chars().count() < 60, "{long}");
}

/// Quit closes the main window for good and nothing else, so what ends with Observatory
/// (replies, plug-in servers, commands, the Ollama it started) ends exactly as at any exit. The
/// parts themselves are tested where they live (`lifecycle::shutdown`, `local_ai::supervisor`).
#[test]
fn quit_goes_through_the_usual_shutdown() {
    let bridge = include_str!("bridge.rs");
    let quit =
        &bridge[bridge.find("pub fn quit<").unwrap()..bridge.find("pub fn on_close<").unwrap()];
    assert!(quit.contains("window.destroy()") && !quit.contains("process::exit"));
    let main = include_str!("../main.rs");
    let exit = &main[main.find("RunEvent::Exit =>").unwrap()..];
    assert!(exit[..200].contains("orderly_shutdown(app)"));
    let shutdown =
        &main[main.find("fn orderly_shutdown").unwrap()..main.find("fn main()").unwrap()];
    for part in ["lifecycle::shutdown::run(", ".supervisor().shutdown("] {
        assert!(shutdown.contains(part), "{part}");
    }
}
