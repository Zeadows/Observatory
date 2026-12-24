//! Closing and quitting on Tauri's mock runtime. No real icon is made, which is also the case under
//! test: an icon that was "made" but that the system doesn't have.

use super::*;
use crate::test_support::TempDir;
use std::cell::RefCell;
use std::rc::Rc;
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};
use tauri::{RunEvent, WebviewWindowBuilder};

fn app(dir: &TempDir) -> tauri::App<MockRuntime> {
    let store = Arc::new(SettingsStore::open(&dir.0).unwrap());
    super::super::save_keep_running(&store, true).unwrap();
    super::super::save_told(&store).unwrap();
    let app = mock_builder().build(mock_context(noop_assets())).unwrap();
    let client = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
    app.manage(Tray::<MockRuntime>::new(store, client));
    app.manage(CloseGuard::default());
    WebviewWindowBuilder::new(&app, MAIN, Default::default())
        .build()
        .unwrap();
    app
}

/// Windows only: menu items need GTK elsewhere, and there [`missing`] is what looks.
#[cfg(windows)]
#[test]
fn a_window_is_not_hidden_when_the_system_has_no_icon() {
    let dir = TempDir::new();
    let app = app(&dir);
    let item = |id: &str| MenuItem::with_id(&app, id, id, true, None::<&str>).unwrap();
    let tray = state(app.handle()).unwrap();
    *lock(&tray.live) = Some(Live {
        quick: item("quick"),
        status: item("status"),
        game: None,
    });
    let window = app.get_webview_window(MAIN).unwrap();
    assert!(
        !on_close(&window.as_ref().window()),
        "the close goes on, as with the setting off"
    );
    let status = tray.status(is_there(app.handle()));
    assert_eq!(status["shown"], false);
    assert_eq!(status["problem"], NOT_THERE);
    assert_eq!(tray.status(true)["shown"], true);
    assert_eq!(tray.status(true)["problem"], Value::Null);
}

/// Quit asks about unsaved text first, then ends the app by its usual exit, whatever the setting.
#[test]
fn quit_asks_about_unsaved_text_and_then_exits() {
    let dir = TempDir::new();
    let app = app(&dir);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&seen);
    let mut turns = 0;
    app.run_return(move |app, event| match event {
        RunEvent::Ready => {
            app.state::<CloseGuard>().set(true);
            quit(app);
            log.borrow_mut().push("asked");
        }
        RunEvent::MainEventsCleared => {
            turns += 1;
            assert!(turns < 5, "Quit did not end the app");
            if turns == 1 {
                log.borrow_mut().push("still open");
                app.state::<CloseGuard>().set(false); // saved or discarded
                quit(app);
            }
        }
        RunEvent::ExitRequested { .. } => log.borrow_mut().push("exit asked"),
        RunEvent::Exit => log.borrow_mut().push("exit"),
        _ => {}
    });
    assert_eq!(
        *seen.borrow(),
        ["asked", "still open", "exit asked", "exit"]
    );
}
