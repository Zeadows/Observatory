//! S12a: the main window's own title bar on Windows, and Windows 11 Snap Layouts for it.
//!
//! On Windows the main window has no system title bar (`decorations: false`, set in
//! [`crate::worker_csp::create_main_window`]); the page draws one row with the app's own
//! minimise, maximise/restore and close buttons (`js/titlebar.js`). Linux keeps its native
//! title bar, so nothing here runs there. Tauri keeps the window's shadow, the native resize
//! edges (its own `undecorated_resizing` child window), Win+arrow snapping, and Aero Snap
//! dragging through `data-tauri-drag-region` (`start_dragging`).
//!
//! **Snap Layouts.** Windows 11 shows the snap flyout while the mouse rests on a window's
//! maximise button, which it recognises because the window under the mouse answers
//! `WM_NCHITTEST` with `HTMAXBUTTON` (Microsoft's "Support snap layouts for desktop apps").
//! The page cannot answer that: WebView2 draws it in child windows that belong to the
//! `msedgewebview2.exe` process, so neither the top-level window nor any subclass of ours ever
//! sees the hit test for that spot. The same problem is why Tauri puts its own child window over
//! the resize edges. We do the same for the maximise button: [`install`] creates one small,
//! invisible child window of our own (class `ObservatorySnapMaxButton`, in our process and on
//! the main thread) exactly over the page's maximise button, above the WebView. It answers every
//! hit test with `HTMAXBUTTON`, so Windows offers Snap Layouts there; a click (button down and up
//! on it) maximises or restores the window with `ShowWindow`; hovering and pressing are sent to
//! the page as the [`HOVER_EVENT`] event so the button it draws still lights up. Keyboard and
//! screen-reader use go to the page's own button, which this window does not cover for them.
//!
//! The geometry is shared with the page through two numbers: the buttons are
//! [`BUTTON_WIDTH`] CSS pixels wide and the bar [`BAR_HEIGHT`] tall (`--winbtn-w` and
//! `--titlebar-h` in `css/tokens.css`; a node test checks they agree), and maximise is the
//! second button from the right. [`reposition`] follows every resize and display-scale change.
//!
//! No crate was added: `windows-sys` 0.61.2 is already in Cargo.lock (through Tauri and
//! `observatory-core`). Not verified in a real window (none may be opened by the agents): see
//! HANDOFF, S12a.
// Only the Windows code and the tests use the geometry; Linux builds keep it for the tests.
#![cfg_attr(not(windows), allow(dead_code))]

/// The page's window buttons are this many CSS pixels wide (`--winbtn-w`).
pub const BUTTON_WIDTH: i32 = 46;
/// The page's top bar is this many CSS pixels tall (`--titlebar-h`).
pub const BAR_HEIGHT: i32 = 40;
/// Buttons to the right of maximise: close.
pub const MAX_INDEX_FROM_RIGHT: i32 = 1;
/// Sent to the main window when the mouse enters or leaves the maximise button (payload
/// `"hover"`, `"press"` or `"none"`), because the page itself can't see the mouse there.
pub const HOVER_EVENT: &str = "window-max-hover";

/// CSS pixels to physical pixels at `dpi` (96 = 100 %), rounded, at least 1.
pub fn scaled(css: i32, dpi: u32) -> i32 {
    let dpi = if dpi == 0 { 96 } else { dpi as i64 };
    ((css as i64 * dpi + 48) / 96).max(1) as i32
}

/// Where the maximise button is, in the window's client area (physical pixels): `(x, y, width,
/// height)` for a client area `client_width` wide at `dpi`.
pub fn max_button_rect(client_width: i32, dpi: u32) -> (i32, i32, i32, i32) {
    let w = scaled(BUTTON_WIDTH, dpi);
    let h = scaled(BAR_HEIGHT, dpi);
    let x = (client_width - w * (MAX_INDEX_FROM_RIGHT + 1)).max(0);
    (x, 0, w, h)
}

#[cfg(windows)]
pub use win::{install, reposition};

#[cfg(windows)]
mod win {
    use super::{HOVER_EVENT, max_button_rect};
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use tauri::{AppHandle, Emitter, Manager};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::HBRUSH;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, GetClientRect, GetParent, HTMAXBUTTON, HWND_TOP, IsZoomed,
        RegisterClassExW, SW_MAXIMIZE, SW_RESTORE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos,
        ShowWindow, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP,
        WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_NCRBUTTONDOWN, WM_NCRBUTTONUP, WNDCLASSEXW, WS_CHILD,
        WS_CLIPSIBLINGS, WS_VISIBLE,
    };

    /// The overlay's window class, UTF-16 with its terminating zero.
    const CLASS: *const u16 = windows_sys::w!("ObservatorySnapMaxButton");

    static APP: OnceLock<AppHandle> = OnceLock::new();
    /// The overlay window (0 when there is none).
    static OVERLAY: AtomicIsize = AtomicIsize::new(0);
    static HOVER: AtomicBool = AtomicBool::new(false);
    static PRESSED: AtomicBool = AtomicBool::new(false);
    static CLASS_DONE: OnceLock<bool> = OnceLock::new();

    fn tell_page(state: &str) {
        if let Some(app) = APP.get() {
            let _ = app.emit_to("main", HOVER_EVENT, state);
        }
    }

    unsafe extern "system" fn overlay_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            // The whole overlay is the maximise button: Windows 11 shows Snap Layouts here.
            WM_NCHITTEST => return HTMAXBUTTON as LRESULT,
            WM_NCMOUSEMOVE => {
                if !HOVER.swap(true, Ordering::SeqCst) {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE | TME_NONCLIENT,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: `track` is a valid, initialised TRACKMOUSEEVENT for our window.
                    unsafe { TrackMouseEvent(&mut track) };
                    tell_page("hover");
                }
                // The system's own handling (it shows the snap flyout from here).
                // SAFETY: forwarding the message we were given to the default procedure.
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            WM_NCMOUSELEAVE => {
                HOVER.store(false, Ordering::SeqCst);
                PRESSED.store(false, Ordering::SeqCst);
                tell_page("none");
                return 0;
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
                PRESSED.store(true, Ordering::SeqCst);
                tell_page("press");
                return 0;
            }
            WM_NCLBUTTONUP => {
                if PRESSED.swap(false, Ordering::SeqCst) {
                    // SAFETY: plain Win32 calls on our own window's parent (the main window).
                    unsafe {
                        let parent = GetParent(hwnd);
                        if !parent.is_null() {
                            let cmd = if IsZoomed(parent) != 0 {
                                SW_RESTORE
                            } else {
                                SW_MAXIMIZE
                            };
                            ShowWindow(parent, cmd);
                        }
                    }
                }
                tell_page(if HOVER.load(Ordering::SeqCst) {
                    "hover"
                } else {
                    "none"
                });
                return 0;
            }
            // No system menu or other caption behaviour from a right click here.
            WM_NCRBUTTONDOWN | WM_NCRBUTTONUP => return 0,
            _ => {}
        }
        // SAFETY: forwarding the message we were given to the default procedure.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn register_class() -> bool {
        *CLASS_DONE.get_or_init(|| {
            // SAFETY: a fully initialised class description whose name and procedure live for
            // the whole program.
            unsafe {
                let class = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: 0,
                    lpfnWndProc: Some(overlay_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: GetModuleHandleW(std::ptr::null()),
                    hIcon: std::ptr::null_mut(),
                    hCursor: std::ptr::null_mut(),
                    // No background: nothing is ever painted, the page's button shows through.
                    hbrBackground: std::ptr::null_mut::<c_void>() as HBRUSH,
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: CLASS,
                    hIconSm: std::ptr::null_mut(),
                };
                RegisterClassExW(&class) != 0
            }
        })
    }

    /// Creates the overlay over the main window's maximise button. Call once, on the main
    /// thread, after the main window is built. Does nothing if it can't (no snap flyout then,
    /// and the page's button still works).
    pub fn install(window: &tauri::WebviewWindow) {
        let _ = APP.set(window.app_handle().clone());
        let Ok(parent) = window.hwnd() else { return };
        let parent = parent.0 as HWND;
        if parent.is_null() || OVERLAY.load(Ordering::SeqCst) != 0 || !register_class() {
            return;
        }
        // SAFETY: creating a child of our own top-level window with our registered class.
        let overlay = unsafe {
            CreateWindowExW(
                0,
                CLASS,
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                parent,
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };
        if overlay.is_null() {
            return;
        }
        OVERLAY.store(overlay as isize, Ordering::SeqCst);
        reposition();
    }

    /// Moves the overlay onto the maximise button again (after a resize, a maximise or restore,
    /// or a change of display scale) and keeps it above the WebView.
    pub fn reposition() {
        let overlay = OVERLAY.load(Ordering::SeqCst) as HWND;
        if overlay.is_null() {
            return;
        }
        // SAFETY: plain Win32 calls on our own child window and its parent.
        unsafe {
            let parent = GetParent(overlay);
            if parent.is_null() {
                return;
            }
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetClientRect(parent, &mut rect) == 0 {
                return;
            }
            let (x, y, w, h) = max_button_rect(rect.right - rect.left, GetDpiForWindow(parent));
            SetWindowPos(
                overlay,
                HWND_TOP,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overlay_sits_on_the_second_button_from_the_right_at_every_scale() {
        assert_eq!(max_button_rect(1280, 96), (1280 - 92, 0, 46, 40));
        // 150 %: 69 × 60 physical pixels.
        assert_eq!(max_button_rect(1920, 144), (1920 - 138, 0, 69, 60));
        // 125 %: 46 × 1.25 = 57.5 → 58, 40 × 1.25 = 50.
        assert_eq!(max_button_rect(1600, 120), (1600 - 116, 0, 58, 50));
        // A missing DPI reads as 100 %, and a tiny window never puts it off-screen.
        assert_eq!(max_button_rect(1280, 0), (1188, 0, 46, 40));
        assert_eq!(max_button_rect(10, 96).0, 0);
    }

    /// The page draws its buttons with the same numbers (tokens.css).
    #[test]
    fn the_page_uses_the_same_button_size() {
        let tokens = include_str!("../../ui/css/tokens.css");
        assert!(tokens.contains(&format!("--winbtn-w: {BUTTON_WIDTH}px;")));
        assert!(tokens.contains(&format!("--titlebar-h: {BAR_HEIGHT}px;")));
        let titlebar = include_str!("../../ui/js/titlebar.js");
        assert!(titlebar.contains(&format!("'{HOVER_EVENT}'")));
    }
}
