// Dependency-free SVG time chart for 0–100 % series, with a hover/scrub layer.
//
// - Drawn at the host's real pixel size (ResizeObserver), so text and strokes are crisp.
// - Never more than ~1 vertex per 2 px: dense history is bucketed (chartmath.bucketize). The
//   line follows the bucket mean; a faint band shows each bucket's min–max so spikes survive.
// - Built once; each refresh only rewrites path data and moves a few elements. Rebuilding the
//   SVG every second once cost ~10 % of a CPU core in WebView2.
// - Hover or keyboard scrub: a hairline snaps to the nearest moment and reports its age through
//   `onHover`, so a page can show the same moment on several charts. The chart under the
//   pointer shows a tooltip; the others show a small value next to their dot.
// - The scale's two ends ("100%", "0%", or the fitted range) are always labelled, faintly;
//   the guide labels in between appear while hovering, focused, or zoomed ("Fit"), so the resting
//   chart stays clean but a zoomed scale is never unlabelled.

import {
  bucketize, runsOf, yDomain, nearestEntry, formatAgo, guideLabels,
} from './chartmath.js';

const NS = 'http://www.w3.org/2000/svg';
const H = 140;
const PAD = { top: 10, right: 8, bottom: 4, left: 0 };
const PX_PER_VERTEX = 2;
const START_MARK_MIN_SHARE = 0.06; // mark the session start when this much of the window is empty

function svgEl(name, attrs = {}, parent) {
  const node = document.createElementNS(NS, name);
  for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, v);
  if (parent) parent.append(node);
  return node;
}

function clockAt(ageSecs) {
  return new Date(Date.now() - ageSecs * 1000)
    .toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

const pct = (v) => `${v.toFixed(1)}%`;

export class TimeChart {
  /**
   * @param {HTMLElement} host  empty container; becomes position: relative
   * @param {object} o
   * @param {number} o.series   1–4, selects the colour classes
   * @param {string} o.label    accessible name, e.g. "CPU usage"
   * @param {(age: number|null, source: TimeChart) => void} [o.onHover]
   */
  constructor(host, { series, label, onHover }) {
    this.host = host;
    this.label = label;
    this.onHover = onHover ?? (() => {});
    this.width = 0;
    this.fit = false;
    this.data = null; // last update() arguments
    this.view = null; // { entries, bucketSecs, domain, windowSecs }
    this.hoverAge = null;
    this.hoverIsSource = false;
    this.gridKey = '';

    host.classList.add('tchart');
    host.tabIndex = 0;
    host.setAttribute('role', 'img');
    host.setAttribute('aria-roledescription', 'chart');

    const svg = svgEl('svg', { class: 'chart', height: H, 'aria-hidden': 'true' });
    this.svg = svg;
    this.grid = svgEl('g', { class: 'grid' }, svg);
    this.startMark = svgEl('g', { class: 'start-mark' }, svg);
    this.startLine = svgEl('line', {}, this.startMark);
    this.startText = svgEl('text', { 'text-anchor': 'end' }, this.startMark);
    this.startText.textContent = 'Observatory started';
    this.band = svgEl('path', { class: `band s${series}`, d: '' }, svg);
    this.area = svgEl('path', { class: `area s${series}`, d: '' }, svg);
    this.line = svgEl('path', { class: `line s${series}`, d: '' }, svg);
    this.endDot = svgEl('circle', { class: `end-dot s${series}`, r: 3.5 }, svg);
    this.hover = svgEl('g', { class: 'hover' }, svg);
    this.hoverLine = svgEl('line', { class: 'hover-line' }, this.hover);
    this.hoverDot = svgEl('circle', { class: `hover-dot s${series}`, r: 4 }, this.hover);
    this.hoverValue = svgEl('text', { class: 'hover-value' }, this.hover);

    this.tip = document.createElement('div');
    this.tip.className = 'tchart-tip';
    this.tip.setAttribute('role', 'status');
    this.tip.setAttribute('aria-live', 'polite');
    this.tipValue = document.createElement('strong');
    this.tipTime = document.createElement('span');
    this.tipDetail = document.createElement('span');
    this.tipDetail.className = 'tip-detail';
    this.tip.append(this.tipValue, this.tipTime, this.tipDetail);

    this.empty = document.createElement('div');
    this.empty.className = 'empty';
    this.empty.textContent = 'Collecting samples…';

    host.replaceChildren(svg, this.tip, this.empty);
    this.#hideHover();

    svg.addEventListener('pointermove', (e) => this.#pointer(e));
    svg.addEventListener('pointerdown', (e) => this.#pointer(e));
    svg.addEventListener('pointerleave', () => this.onHover(null, this));
    host.addEventListener('keydown', (e) => this.#key(e));
    host.addEventListener('focus', () => {
      if (this.hoverAge === null && this.view) this.#hoverAtIndex(this.#lastIndex());
      host.classList.add('focused');
    });
    host.addEventListener('blur', () => {
      host.classList.remove('focused');
      this.onHover(null, this);
    });

    new ResizeObserver(() => {
      const w = Math.round(host.clientWidth);
      if (w > 0 && w !== this.width) {
        this.width = w;
        this.svg.setAttribute('width', w);
        this.svg.setAttribute('viewBox', `0 0 ${w} ${H}`);
        this.gridKey = '';
        if (this.data) this.update(this.data);
      }
    }).observe(host);
  }

  /** Zooms the scale to the data (true) or the fixed 0–100 % (false). */
  setFit(fit) {
    this.fit = fit;
    this.host.classList.toggle('fit', fit);
    if (this.data) this.update(this.data);
  }

  /**
   * Redraws with new history. Returns how many readings are drawn.
   * @param {object} d
   * @param {Array<[number, number|null]>} d.points  [ageSecs, value], oldest first
   * @param {number} d.windowSecs
   * @param {number} d.maxGapSecs  a longer gap between readings breaks the line
   * @param {string} [d.emptyText]
   */
  update(d) {
    this.data = d;
    const { points, windowSecs, maxGapSecs, emptyText = 'Collecting samples…' } = d;
    const drawn = points.filter(([, v]) => Number.isFinite(v)).length;
    this.empty.hidden = drawn > 0;
    if (this.empty.textContent !== emptyText) this.empty.textContent = emptyText;
    if (!this.width) return drawn; // not laid out yet; the ResizeObserver will call back

    const plotW = this.width - PAD.left - PAD.right;
    const target = Math.max(30, Math.floor(plotW / PX_PER_VERTEX));
    const { entries, bucketSecs } = bucketize(points, { windowSecs, target });
    const domain = yDomain(entries, { fit: this.fit });
    const gap = Math.max(maxGapSecs, bucketSecs * 1.5);
    this.view = { entries, bucketSecs, domain, windowSecs, gap };

    const x = (age) => PAD.left + (1 - age / windowSecs) * plotW;
    const span = domain.hi - domain.lo;
    const plotH = H - PAD.top - PAD.bottom;
    const y = (v) => PAD.top + (1 - (Math.min(domain.hi, Math.max(domain.lo, v)) - domain.lo) / span) * plotH;
    this.x = x;
    this.y = y;
    this.ageAt = (px) => Math.min(windowSecs, Math.max(0, (1 - (px - PAD.left) / plotW) * windowSecs));

    this.#drawGrid(domain, y);

    const r = (n) => Math.round(n * 10) / 10;
    const line = [];
    const area = [];
    const band = [];
    const base = r(y(domain.lo));
    for (const run of runsOf(entries, gap)) {
      const pts = run.map((e) => `${r(x(e.age))},${r(y(e.mean))}`);
      line.push(run.length === 1 ? `M${pts[0]}h0` : `M${pts.join('L')}`);
      if (run.length > 1) {
        area.push(`M${r(x(run[0].age))},${base}L${pts.join('L')}L${r(x(run[run.length - 1].age))},${base}Z`);
        if (bucketSecs) {
          const top = run.map((e) => `${r(x(e.age))},${r(y(e.max))}`);
          const bottom = run.map((e) => `${r(x(e.age))},${r(y(e.min))}`).reverse();
          band.push(`M${top.join('L')}L${bottom.join('L')}Z`);
        }
      }
    }
    setD(this.line, line.join(''));
    setD(this.area, area.join(''));
    setD(this.band, band.join(''));

    // A dot marks "now" when the newest reading is current.
    const last = this.#lastIndex();
    const newest = last >= 0 ? entries[last] : null;
    if (newest && newest.age <= gap + 1) {
      this.endDot.setAttribute('cx', r(x(newest.age)));
      this.endDot.setAttribute('cy', r(y(newest.mean)));
      this.endDot.style.display = '';
    } else {
      this.endDot.style.display = 'none';
    }

    // When the session is younger than the window, say why the left part is empty.
    const first = entries.find(Boolean);
    const emptyShare = first ? (windowSecs - first.age) / windowSecs : 0;
    if (first && emptyShare > START_MARK_MIN_SHARE) {
      const sx = r(x(first.age));
      this.startLine.setAttribute('x1', sx);
      this.startLine.setAttribute('x2', sx);
      this.startLine.setAttribute('y1', PAD.top);
      this.startLine.setAttribute('y2', H - PAD.bottom);
      this.startText.setAttribute('x', sx - 8);
      this.startText.setAttribute('y', PAD.top + 22);
      this.startText.style.display = sx > 150 ? '' : 'none';
      this.startMark.style.display = '';
    } else {
      this.startMark.style.display = 'none';
    }

    this.host.setAttribute('aria-label', this.#summary(newest));
    if (this.hoverAge !== null) this.showHover(this.hoverAge, this.hoverIsSource);
    return drawn;
  }

  /** Shows the moment `age` seconds ago (null hides). `isSource`: this chart has the pointer. */
  showHover(age, isSource) {
    this.hoverAge = age;
    this.hoverIsSource = isSource;
    // Nothing to read on an empty chart: no crosshair over the "Collecting samples…" note.
    if (age === null || !this.view || this.#lastIndex() < 0) {
      this.#hideHover();
      return;
    }
    this.host.classList.add('hovering');
    const { entries, bucketSecs, gap } = this.view;
    const i = nearestEntry(entries, age, Math.max(gap, bucketSecs));
    const e = i >= 0 ? entries[i] : null;
    const hx = Math.round(this.x(e ? e.age : age)) + 0.5;
    this.hoverLine.setAttribute('x1', hx);
    this.hoverLine.setAttribute('x2', hx);
    this.hoverLine.setAttribute('y1', PAD.top);
    this.hoverLine.setAttribute('y2', H - PAD.bottom);
    this.hover.style.display = '';

    const nearRight = hx > this.width - 64;
    if (e) {
      const hy = this.y(e.mean);
      this.hoverDot.setAttribute('cx', hx);
      this.hoverDot.setAttribute('cy', hy);
      this.hoverDot.style.display = '';
      // The other charts show their value at the same moment beside the dot.
      this.hoverValue.textContent = pct(e.mean);
      this.hoverValue.setAttribute('x', nearRight ? hx - 8 : hx + 8);
      this.hoverValue.setAttribute('y', Math.min(H - PAD.bottom - 4, Math.max(PAD.top + 10, hy + 4)));
      this.hoverValue.setAttribute('text-anchor', nearRight ? 'end' : 'start');
      this.hoverValue.style.display = isSource ? 'none' : '';
    } else {
      this.hoverDot.style.display = 'none';
      this.hoverValue.style.display = 'none';
    }

    if (!isSource) {
      this.tip.hidden = true;
      return;
    }
    const when = e ? e.age : age;
    this.tipValue.textContent = e ? pct(e.mean) : 'No reading';
    this.tipTime.textContent = `${clockAt(when)} · ${formatAgo(when)}`;
    const spread = e && e.n > 1 && e.max - e.min >= 0.1;
    this.tipDetail.textContent = spread
      ? `${pct(e.min)}–${pct(e.max)} over ${bucketSecs.toFixed(1)} s`
      : '';
    this.tipDetail.hidden = !spread;
    this.tip.hidden = false;
    // Beside the hairline, flipping to the left near the right edge.
    const tipW = this.tip.offsetWidth;
    const left = hx + 12 + tipW > this.width ? hx - 12 - tipW : hx + 12;
    this.tip.style.transform = `translate(${Math.max(0, Math.round(left))}px, 6px)`;
  }

  #hideHover() {
    this.host.classList.remove('hovering');
    this.hover.style.display = 'none';
    this.tip.hidden = true;
  }

  #lastIndex() {
    const entries = this.view?.entries ?? [];
    for (let i = entries.length - 1; i >= 0; i--) if (entries[i]) return i;
    return -1;
  }

  #hoverAtIndex(i) {
    const e = this.view?.entries[i];
    if (e) this.onHover(e.age, this);
  }

  #pointer(event) {
    if (!this.view) return;
    const rect = this.svg.getBoundingClientRect();
    this.onHover(this.ageAt(event.clientX - rect.left), this);
  }

  #key(event) {
    if (!this.view) return;
    const { entries } = this.view;
    const present = entries.map((e, i) => (e ? i : -1)).filter((i) => i >= 0);
    if (!present.length) return;
    const current = this.hoverAge === null ? -1 : nearestEntry(entries, this.hoverAge, Infinity);
    const pos = present.indexOf(current);
    const step = event.shiftKey ? 10 : 1;
    let next = null;
    if (event.key === 'ArrowLeft') next = present[Math.max(0, (pos < 0 ? present.length : pos) - step)];
    else if (event.key === 'ArrowRight') next = present[Math.min(present.length - 1, (pos < 0 ? present.length - 1 : pos + step))];
    else if (event.key === 'Home') next = present[0];
    else if (event.key === 'End') next = present[present.length - 1];
    else if (event.key === 'Escape') {
      this.host.blur();
      return;
    } else return;
    event.preventDefault();
    this.#hoverAtIndex(next);
  }

  #drawGrid(domain, y) {
    const key = `${this.width}|${domain.lo}|${domain.hi}`;
    if (key === this.gridKey) return;
    this.gridKey = key;
    const nodes = [];
    const lines = this.fit ? domain.ticks : [25, 50, 75];
    for (const v of lines) {
      const gy = Math.round(y(v)) + 0.5;
      nodes.push(svgEl('line', { class: 'gridline', x1: PAD.left, x2: this.width - PAD.right, y1: gy, y2: gy }));
    }
    for (const { value, text, edge } of guideLabels(domain)) {
      const gy = y(value);
      // Labels sit just above their line; the top one sits below it so it is not cut off.
      const ty = value === domain.hi ? gy + 11 : gy - 3;
      const label = svgEl('text', { class: edge ? 'guide-label edge' : 'guide-label', x: 4, y: Math.round(ty) });
      label.textContent = text;
      nodes.push(label);
    }
    this.grid.replaceChildren(...nodes);
  }

  #summary(newest) {
    if (!newest) return `${this.label}: no readings yet`;
    return `${this.label}: ${pct(newest.mean)} now. Use the arrow keys to read earlier values.`;
  }
}

function setD(path, d) {
  if (path.getAttribute('d') !== d) path.setAttribute('d', d);
}
