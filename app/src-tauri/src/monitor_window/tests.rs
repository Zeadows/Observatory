use super::*;
use crate::test_support::TempDir;
use observatory_chats::JsonValue;

fn window_in(dir: &TempDir) -> (MonitorWindow, Arc<SettingsStore>) {
    let store = Arc::new(SettingsStore::open(&dir.0).unwrap());
    (MonitorWindow::new(Arc::clone(&store)), store)
}

fn saved(text: &str) -> JsonObject {
    observatory_chats::Settings::clean(&JsonValue::parse(text).unwrap()).monitor_window()
}

const ONE_SCREEN: [Screen; 1] = [Screen {
    x: 0,
    y: 0,
    width: 1920,
    height: 1080,
}];

#[test]
fn telemetry_follows_the_main_window_unless_the_pop_out_can_be_seen() {
    assert!(telemetry_should_run(true, false), "as before S10");
    assert!(!telemetry_should_run(false, false), "as before S10");
    assert!(
        telemetry_should_run(false, true),
        "main minimised, pop-out shown"
    );
    assert!(telemetry_should_run(true, true));
}

#[test]
fn a_minimised_or_odd_geometry_is_never_remembered() {
    let good = Geometry {
        x: 100,
        y: 80,
        width: 480,
        height: 640,
    };
    assert!(worth_keeping(&good, false));
    assert!(!worth_keeping(&good, true), "minimised");
    let parked = Geometry {
        x: -32000,
        y: -32000,
        ..good
    };
    assert!(!worth_keeping(&parked, false), "Windows' parked position");
    let tiny = Geometry {
        width: 0,
        height: 0,
        ..good
    };
    assert!(!worth_keeping(&tiny, false));
    let huge = Geometry {
        width: 20_000,
        ..good
    };
    assert!(!worth_keeping(&huge, false));
    // A second screen to the left has negative coordinates: kept.
    let left = Geometry { x: -1500, ..good };
    assert!(worth_keeping(&left, false));
}

#[test]
fn the_size_falls_back_to_the_default_and_never_below_the_minimum() {
    assert_eq!(size_from(&saved("{}")), DEFAULT_SIZE);
    assert_eq!(
        size_from(&saved(
            r#"{"monitorWindow": {"width": 600, "height": 420}}"#
        )),
        (600, 420)
    );
    assert_eq!(
        size_from(&saved(r#"{"monitorWindow": {"width": 100, "height": 50}}"#)),
        MIN_SIZE
    );
    assert_eq!(
        size_from(&saved(r#"{"monitorWindow": {"width": 600}}"#)),
        DEFAULT_SIZE,
        "both or neither"
    );
    assert_eq!(
        size_from(&saved(
            r#"{"monitorWindow": {"width": 99999, "height": 500}}"#
        )),
        DEFAULT_SIZE
    );
}

#[test]
fn a_position_is_restored_only_while_it_is_on_a_screen() {
    let at = |text: &str, screens: &[Screen]| position_from(&saved(text), screens);
    assert_eq!(
        at("{}", &ONE_SCREEN),
        None,
        "nothing saved: the system places it"
    );
    assert_eq!(
        at(r#"{"monitorWindow": {"x": 1200, "y": 300}}"#, &ONE_SCREEN),
        Some((1200, 300))
    );
    // Its screen was unplugged: off every screen now.
    assert_eq!(
        at(r#"{"monitorWindow": {"x": 2500, "y": 300}}"#, &ONE_SCREEN),
        None
    );
    // Only the right edge on screen, the title bar's grip off it.
    assert_eq!(
        at(r#"{"monitorWindow": {"x": -400, "y": 300}}"#, &ONE_SCREEN),
        None
    );
    // A second screen to the left.
    let two = [
        ONE_SCREEN[0],
        Screen {
            x: -1280,
            y: 0,
            width: 1280,
            height: 1024,
        },
    ];
    assert_eq!(
        at(r#"{"monitorWindow": {"x": -1000, "y": 20}}"#, &two),
        Some((-1000, 20))
    );
    assert_eq!(
        at(r#"{"monitorWindow": {"x": -32000, "y": -32000}}"#, &two),
        None
    );
    assert_eq!(
        at(r#"{"monitorWindow": {"x": 10}}"#, &two),
        None,
        "both or neither"
    );
    assert_eq!(
        at(r#"{"monitorWindow": {"x": 10, "y": 10}}"#, &[]),
        None,
        "no screens known"
    );
}

#[test]
fn on_top_and_geometry_are_saved_and_reset_in_settings() {
    let dir = TempDir::new();
    let (w, store) = window_in(&dir);
    assert_eq!(
        w.status(false),
        serde_json::json!({"open": false, "alwaysOnTop": false, "remembered": false})
    );
    w.set_always_on_top(true).unwrap();
    assert!(w.always_on_top());
    // A drag writes nothing; the close writes the last good geometry.
    let g = Geometry {
        x: 40,
        y: 60,
        width: 500,
        height: 700,
    };
    w.remember(g, false);
    w.remember(
        Geometry {
            x: -32000,
            y: -32000,
            width: 0,
            height: 0,
        },
        true,
    );
    assert_eq!(w.status(true)["remembered"], false);
    w.save_geometry().unwrap();
    assert_eq!(
        w.status(true),
        serde_json::json!({"open": true, "alwaysOnTop": true, "remembered": true})
    );
    let file = std::fs::read_to_string(store.file()).unwrap();
    assert!(file.contains("\"monitorWindow\""), "{file}");
    let s = store.get().unwrap().monitor_window();
    assert_eq!(s.get("x").and_then(JsonValue::as_f64), Some(40.0));
    assert_eq!(s.get("height").and_then(JsonValue::as_f64), Some(700.0));
    // Other settings are untouched by these writes.
    assert_eq!(store.get().unwrap().theme(), "system");

    w.reset().unwrap();
    assert_eq!(
        w.status(false),
        serde_json::json!({"open": false, "alwaysOnTop": false, "remembered": false})
    );
    // After a reset, closing the window doesn't bring the old geometry back.
    w.save_geometry().unwrap();
    assert_eq!(w.status(false)["remembered"], false);
}

#[test]
fn nothing_is_written_when_no_geometry_was_seen() {
    let dir = TempDir::new();
    let (w, store) = window_in(&dir);
    w.save_geometry().unwrap();
    assert!(!store.file().exists(), "no settings file was created");
}
