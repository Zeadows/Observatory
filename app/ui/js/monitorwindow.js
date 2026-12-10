// S10: the pop-out Monitor window, as the pages see it: open it, its status
// ({ open, alwaysOnTop, remembered }), "always on top" and Reset. The core sends every change as
// the `monitor-window` event; this keeps the newest status and tells whoever subscribed (the
// Monitor page's button, Settings › Interface, the strip, and the pop-out itself).
// The pop-out window may call only `monitor_window_status` and `monitor_window_set_on_top`
// (capabilities/monitor-window.json); the main window all four.

/** `tauri` is window.__TAURI__. Returns { status, refresh, open, setOnTop, reset, subscribe }. */
export function createMonitorWindow(tauri) {
  const invoke = (cmd, args) => tauri.core.invoke(cmd, args);
  let status = null;
  const subs = new Set();

  function publish(next) {
    if (!next || typeof next !== 'object') return status;
    status = { open: Boolean(next.open), alwaysOnTop: Boolean(next.alwaysOnTop), remembered: Boolean(next.remembered) };
    for (const fn of subs) fn(status);
    return status;
  }

  Promise.resolve(tauri.event?.listen?.('monitor-window', (e) => publish(e.payload))).catch(() => null);

  return {
    get status() { return status; },
    refresh: () => invoke('monitor_window_status').then(publish),
    open: () => invoke('monitor_window_open').then(publish),
    setOnTop: (on) => invoke('monitor_window_set_on_top', { on }).then(publish),
    reset: () => invoke('monitor_window_reset').then(publish),
    subscribe(fn) {
      subs.add(fn);
      if (status) fn(status);
      return () => subs.delete(fn);
    },
  };
}
