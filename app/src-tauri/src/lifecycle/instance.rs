//! One running Observatory (owner decision D1): Tauri's official single-instance plugin
//! (`tauri-plugin-single-instance` 2.5.5, Apache-2.0 OR MIT) is registered first on the
//! builder. A second launch finds the first through the plugin's named mutex and message
//! window, hands over, and exits before its own setup runs, so it never opens the data folder.
//! The first instance then runs [`on_second_launch`]: the window is restored, shown and
//! focused. The arguments and working folder the second launch forwards are ignored and never
//! logged (none are used).
//!
//! The self-tests do not register the plugin, so a self-test run while the owner's app is
//! open still works (it uses its own temporary data folder and lock).
//!
//! Independent of the plugin, `lifecycle/lock.rs` holds an OS lock on the data folder.

use crate::applog;
use tauri::{AppHandle, Manager, Runtime, WebviewWindow};

/// The window operations a second launch needs, so the order can be tested without a window.
pub trait FrontWindow {
    fn unminimize(&self) -> Result<(), String>;
    fn show(&self) -> Result<(), String>;
    fn set_focus(&self) -> Result<(), String>;
}

impl<R: Runtime> FrontWindow for WebviewWindow<R> {
    fn unminimize(&self) -> Result<(), String> {
        WebviewWindow::unminimize(self).map_err(|e| e.to_string())
    }
    fn show(&self) -> Result<(), String> {
        WebviewWindow::show(self).map_err(|e| e.to_string())
    }
    fn set_focus(&self) -> Result<(), String> {
        WebviewWindow::set_focus(self).map_err(|e| e.to_string())
    }
}

/// Restores (if minimised), shows (if hidden) and focuses the window, in that order. Every
/// step runs even when an earlier one fails; the failures are returned.
pub fn bring_to_front(window: &impl FrontWindow) -> Vec<String> {
    [
        ("restore", window.unminimize()),
        ("show", window.show()),
        ("focus", window.set_focus()),
    ]
    .into_iter()
    .filter_map(|(step, r)| r.err().map(|e| format!("{step}: {e}")))
    .collect()
}

/// The plugin's callback in the first instance.
pub fn on_second_launch<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window("main") else {
        applog::info("second launch: no window to bring forward");
        return;
    };
    let failed = bring_to_front(&window);
    if failed.is_empty() {
        applog::info("second launch: brought the window to the front");
    } else {
        applog::info(&format!(
            "second launch: could not bring the window forward ({})",
            failed.join("; ")
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<&'static str>>,
        fail_show: bool,
    }

    impl FrontWindow for Fake {
        fn unminimize(&self) -> Result<(), String> {
            self.calls.borrow_mut().push("unminimize");
            Ok(())
        }
        fn show(&self) -> Result<(), String> {
            self.calls.borrow_mut().push("show");
            if self.fail_show {
                Err("gone".into())
            } else {
                Ok(())
            }
        }
        fn set_focus(&self) -> Result<(), String> {
            self.calls.borrow_mut().push("set_focus");
            Ok(())
        }
    }

    #[test]
    fn a_second_launch_restores_shows_then_focuses() {
        let w = Fake::default();
        assert!(bring_to_front(&w).is_empty());
        assert_eq!(*w.calls.borrow(), ["unminimize", "show", "set_focus"]);
    }

    #[test]
    fn a_failing_step_does_not_skip_the_focus() {
        let w = Fake {
            fail_show: true,
            ..Fake::default()
        };
        assert_eq!(bring_to_front(&w), ["show: gone"]);
        assert_eq!(*w.calls.borrow(), ["unminimize", "show", "set_focus"]);
    }

    /// The plugin is the first thing on the builder and stays out of the self-tests.
    #[test]
    fn the_plugin_is_registered_first_and_never_in_self_test_mode() {
        let main = include_str!("../main.rs");
        let builder = main.find("tauri::Builder::default()").expect("the builder");
        let after = &main[builder..];
        let plugin = after
            .find("tauri_plugin_single_instance::init")
            .expect("the plugin is registered");
        for later in [
            ".invoke_handler(",
            ".setup(",
            ".register_uri_scheme_protocol(",
        ] {
            let at = after.find(later).expect(later);
            assert!(plugin < at, "the plugin must come before {later}");
        }
        assert!(
            after[..plugin].contains("selftest_out.is_none()"),
            "registered only outside the self-tests"
        );
    }
}
