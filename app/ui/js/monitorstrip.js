// S10: the Monitor strip, a slim line on the Chat page (and the summary line of the pop-out
// Monitor): GPU use, graphics memory used of total, the loaded model(s) and the generation
// speed. It sits in the page's flow above the messages, so it never covers them or the
// message box, and it is drawn quietly (muted text, no fill).
//
// Data: the same `telemetry` event the Monitor page gets (no second sampler), the shared
// loaded-models source (pages/loadedsource.js, one /api/ps call every 5 s while something
// shows it) and genspeed.js (fed by the chat's own stream). Nothing is drawn while it is not
// shown or the window is hidden; it catches up when it is.
//
// Accessibility: a labelled group, not a live region, so nothing is announced on each tick;
// a screen reader reads it when the owner moves to it. Each part's full wording is its title.

import { el, setText } from './dom.js';
import { svgIcon } from './icons.js';
import { gpuPart, vramPart, modelsPart, speedPart, STRIP_LABEL } from './monitorstripfmt.js';

const POP_OUT_ICON = ['M14 4h6v6', 'M20 4l-8 8', 'M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5'];
const HIDE_ICON = ['M6 6l12 12', 'M18 6L6 18'];
const SPEED_REDRAW_MS = 500; // the live speed changes with every streamed piece

function iconButton(label, icon, onClick) {
  const b = el('button', 'icon-btn small monitor-strip-btn');
  b.type = 'button';
  b.title = label;
  b.setAttribute('aria-label', label);
  b.append(svgIcon(icon));
  b.addEventListener('click', onClick);
  return b;
}

/**
 * Builds the strip. `tauri` is window.__TAURI__ (telemetry_snapshot and the `telemetry`
 * event), `source` the loaded-models source, `speed` a genspeed tracker. `parts` picks which
 * of 'gpu', 'vram', 'models', 'speed' show; `onHide` / `onPopOut` add those buttons.
 * Returns { el, setActive(bool), render() }.
 */
export function createMonitorStrip({
  tauri, source, speed, parts = ['gpu', 'vram', 'models', 'speed'], onHide = null, onPopOut = null, sourceKey = 'strip',
}) {
  const root = el('div', 'monitor-strip');
  root.dataset.area = 'monitor-strip'; // S12a: its design tokens are listed in appearance.js
  root.setAttribute('role', 'group');
  root.setAttribute('aria-label', STRIP_LABEL);
  const items = new Map();
  for (const part of parts) {
    const item = el('span', 'monitor-strip-item');
    item.dataset.part = part;
    const dot = el('span', 'dot');
    dot.setAttribute('aria-hidden', 'true');
    const text = el('span', 'monitor-strip-text num');
    item.append(dot, text);
    root.append(item);
    items.set(part, { item, text });
  }
  const tools = el('span', 'monitor-strip-tools');
  if (onPopOut) tools.append(iconButton('Pop out the Monitor into its own window', POP_OUT_ICON, onPopOut));
  if (onHide) tools.append(iconButton('Hide the Monitor strip (Settings › Interface turns it back on)', HIDE_ICON, onHide));
  if (tools.childElementCount) root.append(tools);

  let active = false;
  let sample = null;
  let sampleAt = 0;
  let loaded = source?.state ?? null;
  let speedTimer = 0;
  const visible = () => active && !document.hidden;

  function write(part, value) {
    const entry = items.get(part);
    if (!entry) return;
    entry.item.hidden = !value;
    if (!value) return;
    setText(entry.text, value.text);
    if (entry.item.title !== value.title) entry.item.title = value.title;
    if (entry.item.dataset.state !== value.state) entry.item.dataset.state = value.state;
  }

  // The sample's age grows while no new one arrives (a stalled sampler reads as stale).
  const aged = () => (sample && Number.isFinite(sample.age_ms)
    ? { ...sample, age_ms: sample.age_ms + (performance.now() - sampleAt) }
    : sample);

  function render() {
    if (!visible()) return;
    const s = aged();
    write('gpu', gpuPart(s));
    write('vram', vramPart(s));
    write('models', modelsPart(loaded));
    write('speed', speedPart(speed?.current()));
  }

  source?.subscribe((s) => {
    loaded = s;
    render();
  });
  speed?.subscribe(() => {
    if (speedTimer || !visible()) return;
    speedTimer = setTimeout(() => {
      speedTimer = 0;
      render();
    }, SPEED_REDRAW_MS);
  });
  if (items.has('gpu') || items.has('vram')) {
    Promise.resolve(tauri?.core?.invoke('telemetry_snapshot')).then((s) => {
      if (s && !sample) {
        sample = s;
        sampleAt = performance.now();
      }
      render();
    }).catch(() => {});
    Promise.resolve(tauri?.event?.listen?.('telemetry', (e) => {
      sample = e.payload;
      sampleAt = performance.now();
      render();
    })).catch(() => {});
  }
  // The age of the last reply ("2 min ago") and a stalled sampler both need a slow redraw.
  setInterval(render, 5000);
  document.addEventListener('visibilitychange', render);

  return {
    el: root,
    render,
    setActive(on) {
      active = on;
      if (items.has('models')) source?.want(sourceKey, on);
      render();
    },
  };
}
