// S12a: the window buttons at the right of the top bar, on Windows only (the main window has no
// system title bar there; Linux keeps its own, so the buttons stay hidden). Minimise,
// maximise/restore and close call Tauri's window API, which the main window alone may use
// (capabilities/main-window-frame.json). Dragging the bar and double-clicking it to maximise come
// from Tauri's own `data-tauri-drag-region` handling.
//
// Snap Layouts: Rust puts a small native window over the maximise button (window_frame.rs) so
// Windows 11 shows its snap flyout there. That window receives the mouse instead of this page, so
// it tells the page when the mouse is over it ('window-max-hover'), and the button lights up.
// Keyboard and screen readers use the page's own buttons as usual.

/** Rust's HOVER_EVENT (window_frame.rs; a test checks they match). */
export const MAX_HOVER_EVENT = 'window-max-hover';

/** Whether this window draws its own buttons: Windows, as the core says, or as the browser says. */
export function drawsOwnButtons(platform, userAgent = '') {
  if (platform === 'windows') return true;
  if (platform) return false;
  return /Windows/.test(userAgent);
}

/** The maximise button's words for the window's state. */
export function maxButtonLabel(maximized) {
  return maximized ? 'Restore' : 'Maximise';
}

/**
 * Wires the buttons. `tauri` is window.__TAURI__; `platform` the core's word for the system
 * (null when unknown). Never throws: without the window API the buttons stay hidden.
 */
export function startTitlebar(tauri, platform) {
  const box = document.querySelector('#window-controls');
  const max = document.querySelector('#win-max');
  const win = tauri?.window?.getCurrentWindow?.();
  if (!box || !win || !drawsOwnButtons(platform, navigator.userAgent)) return;
  document.documentElement.dataset.titlebar = 'own';
  box.hidden = false;
  const run = (fn) => Promise.resolve().then(fn).catch((err) => console.error(err));

  let maximized = false;
  function show(on) {
    maximized = Boolean(on);
    document.documentElement.toggleAttribute('data-maximized', maximized);
    const label = maxButtonLabel(maximized);
    max.setAttribute('aria-label', label);
    max.title = label;
  }
  const refresh = () => run(async () => show(await win.isMaximized()));

  document.querySelector('#win-min').addEventListener('click', () => run(() => win.minimize()));
  max.addEventListener('click', () => run(async () => {
    await win.toggleMaximize();
    refresh();
  }));
  document.querySelector('#win-close').addEventListener('click', () => run(() => win.close()));
  // Maximised or restored by any means (the snap flyout, Win+arrows, a double-click, dragging).
  Promise.resolve(win.onResized?.(() => refresh())).catch(() => {});
  Promise.resolve(tauri.event?.listen?.(MAX_HOVER_EVENT, (e) => {
    const state = e?.payload;
    max.classList.toggle('is-hover', state === 'hover' || state === 'press');
    max.classList.toggle('is-press', state === 'press');
  })).catch(() => {});
  refresh();
}
