// S10: the pop-out Monitor. The core opens a second native window on `index.html?view=monitor`
// (monitor_window/ in Rust); main.js sees the view and starts this instead of the whole app.
// It runs the same Monitor page code (pages/monitor.js and the Loaded models card, read-only)
// in a compact layout (`html[data-view="monitor"]` in css/features.css), with a summary line
// (loaded models, generation speed) and "Keep on top".
//
// This window's capability (capabilities/monitor-window.json) allows only listening to events,
// the telemetry commands, models_loaded, log_ui_error and its own status and on-top switch, so
// nothing here may call anything else. The generation speed comes from the main window as the
// `monitor-speed` event (the main window sends it; this one cannot send anything).

import { startMonitor } from './pages/monitor.js';
import { startLoadedCard } from './pages/loadedcard.js';
import { createLoadedSource } from './pages/loadedsource.js';
import { createMonitorStrip } from './monitorstrip.js';
import { createMonitorWindow } from './monitorwindow.js';
import { createSpeedTracker } from './genspeed.js';
import { applyCachedTheme } from './settings/store.js';
import { applyCachedInterface } from './settings/interface.js';
import { startAnnouncer, announce } from './announce.js';
import { toggle } from './settings/ui.js';
import { plainError, failedTo } from './errorfmt.js';
import { el, $ } from './dom.js';

export const VIEW = 'monitor';
/** The event the main window sends the generation speed as (genspeed.js `current()`). */
export const SPEED_EVENT = 'monitor-speed';

/** Whether this page is the pop-out Monitor's (the core opens it with `?view=monitor`). */
export function isMonitorWindow(search = location.search) {
  return new URLSearchParams(search).get('view') === VIEW;
}

function showError(message) {
  const banner = $('#error');
  if (!banner) return;
  banner.hidden = !message;
  banner.textContent = message ?? '';
  if (message) announce(message, { priority: 'assertive' });
}

/** Starts the pop-out Monitor. `tauri` is window.__TAURI__. */
export async function startMonitorWindow(tauri) {
  document.documentElement.dataset.view = VIEW;
  applyCachedTheme();
  applyCachedInterface();
  startAnnouncer();
  // The theme follows the main window's choice when it changes there (same storage).
  window.addEventListener('storage', (e) => {
    if (e.key === 'observatory.theme') {
      const root = document.documentElement;
      if (e.newValue === 'dark' || e.newValue === 'light') root.dataset.theme = e.newValue;
      else delete root.dataset.theme;
    } else if (e.key === 'observatory.interface') {
      applyCachedInterface();
    }
  });
  if (!tauri?.core) {
    showError('Observatory core is not connected. Open this window from Observatory.');
    return;
  }
  const invoke = (cmd, args) => tauri.core.invoke(cmd, args);
  const page = $('.page[data-page="monitor"]');

  // The summary line: loaded models and the reply speed (GPU and VRAM are the cards below),
  // then "Keep on top".
  const bar = el('div', 'popout-bar');
  const source = createLoadedSource(() => invoke('models_loaded'));
  const speed = createSpeedTracker();
  Promise.resolve(tauri.event?.listen?.(SPEED_EVENT, (e) => speed.set(e.payload))).catch(() => null);
  const strip = createMonitorStrip({ tauri, source, speed, parts: ['models', 'speed'], sourceKey: 'popout-strip' });
  const mw = createMonitorWindow(tauri);
  const onTop = toggle('Keep this window on top of other windows', (v, input) => {
    mw.setOnTop(v).catch((err) => {
      input.checked = !v;
      showError(failedTo('change “Keep on top”', err));
    });
  });
  const onTopLabel = el('label', 'popout-ontop');
  onTopLabel.append(onTop.el, el('span', '', 'Keep on top'));
  onTopLabel.title = 'Keep this window above other windows, also while you use another app';
  bar.append(strip.el, onTopLabel);
  page.prepend(bar);
  mw.subscribe((st) => { onTop.input.checked = Boolean(st.alwaysOnTop); });
  mw.refresh().catch(() => {});

  try {
    const monitor = await startMonitor(tauri, { onError: showError, autoReport: false });
    const loadedCard = startLoadedCard({ loaded: () => invoke('models_loaded') }, page, { source, readOnly: true });
    monitor.setActive(true);
    loadedCard.setActive(true);
    strip.setActive(true);
  } catch (err) {
    showError(`The Monitor did not start. ${plainError(err)} Close this window and open it again.`);
  }
}
