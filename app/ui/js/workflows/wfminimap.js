// The small map of the whole workflow in the corner: every box and group, the part on screen, and
// a click or drag to go somewhere. The keyboard has "Show all" and the arrow keys for the same.

import { el } from '../dom.js';
import { fadeColour, mixColour } from './wftheme.js';
import { TITLE_H } from './wfgraph.js';

const W = 190;
const H = 124;
const PAD = 8;

/** What the map shows: the rectangle around everything and the part on screen, and its scale. */
export function mapFrame(all, view, width = W, height = H) {
  const x0 = Math.min(all.x, view.x);
  const y0 = Math.min(all.y, view.y);
  const w = Math.max(all.x + all.w, view.x + view.w) - x0;
  const h = Math.max(all.y + all.h, view.y + view.h) - y0;
  const scale = Math.min((width - 2 * PAD) / w, (height - 2 * PAD) / h);
  return { scale, x: x0 - (width / scale - w) / 2, y: y0 - (height / scale - h) / 2 };
}

/** `env` is the graph's; `centre(x, y)` moves the view there. */
export function createMinimap({ env, centre }) {
  const box = el('div', 'wf-minimap');
  box.setAttribute('aria-hidden', 'true'); // a picture of what the box list and keys already give
  const map = el('canvas');
  box.append(map);
  const ctx = map.getContext('2d');
  let frame = null;

  function draw() {
    if (box.hidden) return;
    const { canvas } = env;
    const { graph, ds } = canvas;
    const P = env.palette;
    const dpr = window.devicePixelRatio || 1;
    if (map.width !== Math.round(W * dpr)) {
      map.width = Math.round(W * dpr);
      map.height = Math.round(H * dpr);
    }
    const view = {
      x: -ds.offset[0], y: -ds.offset[1], w: canvas.canvas.clientWidth / ds.scale, h: canvas.canvas.clientHeight / ds.scale,
    };
    const rects = graph._nodes.map((n) => ({
      n, x: n.pos[0], y: n.pos[1] - TITLE_H, w: n.flags.collapsed ? n._collapsed_width ?? 160 : n.size[0], h: n.flags.collapsed ? TITLE_H : n.size[1] + TITLE_H,
    }));
    const all = { x: Infinity, y: Infinity, r: -Infinity, b: -Infinity };
    for (const r of [...rects, ...graph._groups.map((g) => ({ x: g.pos[0], y: g.pos[1], w: g.size[0], h: g.size[1] }))]) {
      all.x = Math.min(all.x, r.x);
      all.y = Math.min(all.y, r.y);
      all.r = Math.max(all.r, r.x + r.w);
      all.b = Math.max(all.b, r.y + r.h);
    }
    const around = all.x === Infinity ? view : { x: all.x, y: all.y, w: all.r - all.x, h: all.b - all.y };
    frame = mapFrame(around, view);
    const { scale } = frame;
    const put = (x, y, w, h) => ctx.fillRect((x - frame.x) * scale, (y - frame.y) * scale, Math.max(1.5, w * scale), Math.max(1.5, h * scale));
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, W, H);
    for (const g of graph._groups) {
      ctx.fillStyle = fadeColour(P.tint.get(g.tone) ?? P.muted, 0.22);
      put(g.pos[0], g.pos[1], g.size[0], g.size[1]);
    }
    const states = { running: P.info, asking: P.warn, done: P.ok, failed: P.bad };
    for (const r of rects) {
      const tint = P.tint.get(r.n.box.color);
      ctx.fillStyle = r.n.selected ? P.accent : states[env.runOf(r.n.id)?.state] ?? (tint ? mixColour(P.muted, tint, 0.6) : P.muted);
      put(r.x, r.y, r.w, r.h);
    }
    ctx.lineWidth = 1.5;
    ctx.strokeStyle = P.accent;
    ctx.strokeRect((view.x - frame.x) * scale, (view.y - frame.y) * scale, view.w * scale, view.h * scale);
  }

  const go = (e) => {
    const r = map.getBoundingClientRect();
    // The map holds still while dragging, or the point under the pointer would run away.
    centre(held.x + (e.clientX - r.left) / held.scale, held.y + (e.clientY - r.top) / held.scale);
  };
  let held = null;
  map.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || !frame) return;
    held = { ...frame };
    map.setPointerCapture(e.pointerId);
    e.preventDefault();
    go(e);
  });
  map.addEventListener('pointermove', (e) => { if (held) go(e); });
  for (const type of ['pointerup', 'pointercancel', 'lostpointercapture']) map.addEventListener(type, () => { held = null; });

  return { el: box, draw };
}
