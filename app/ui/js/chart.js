// Dependency-free SVG line chart for 0–100 % series. Lines break at gaps (see format.segments).
//
// The SVG is built once per host; each refresh only rewrites two `d` attributes. Rebuilding the
// whole tree every second cost ~10 % of a CPU core in WebView2 (measured by the self-test).

import { segments } from './format.js';

const NS = 'http://www.w3.org/2000/svg';
export const W = 600;
export const H = 140;

function el(name, attrs) {
  const node = document.createElementNS(NS, name);
  for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, v);
  return node;
}

const r1 = (n) => Math.round(n * 10) / 10;

/**
 * Pure geometry: SVG path data for the line and the filled area under it.
 * `points` are [ageSecs, value|null], oldest first; newest is drawn at the right.
 * A run of one point becomes a zero-length segment, drawn as a dot by the round line cap.
 */
export function chartPaths(points, { windowSecs, maxGapSecs }) {
  const x = (age) => r1(W - Math.min(1, Math.max(0, age / windowSecs)) * W);
  const y = (v) => r1(H - Math.min(1, Math.max(0, v / 100)) * H);
  const line = [];
  const area = [];
  let drawn = 0;
  for (const run of segments(points, maxGapSecs)) {
    drawn += run.length;
    const coords = run.map(([a, v]) => `${x(a)},${y(v)}`);
    if (run.length === 1) {
      line.push(`M${coords[0]}h0`);
      continue;
    }
    line.push(`M${coords.join('L')}`);
    area.push(`M${x(run[0][0])},${H}L${coords.join('L')}L${x(run[run.length - 1][0])},${H}Z`);
  }
  return { line: line.join(''), area: area.join(''), drawn };
}

function build(host, series, label) {
  const svg = el('svg', {
    class: 'chart',
    viewBox: `0 0 ${W} ${H}`,
    preserveAspectRatio: 'none',
    role: 'img',
    'aria-label': label,
  });
  for (const level of [25, 50, 75]) {
    const y = H - (level / 100) * H;
    svg.append(el('line', { class: 'gridline', x1: 0, x2: W, y1: y, y2: y }));
  }
  const area = el('path', { class: `area s${series}`, d: '' });
  const line = el('path', { class: `line s${series}`, d: '' });
  svg.append(area, line);
  const empty = document.createElement('div');
  empty.className = 'empty';
  empty.textContent = 'Collecting samples…';
  host.replaceChildren(svg, empty);
  return { area, line, empty, d: { area: '', line: '' } };
}

const charts = new WeakMap();

/**
 * Draws `points` into `host`. `series` (1–4) selects the colour class; colours come from CSS
 * so the CSP needs no inline styles. `emptyText` is shown when nothing can be drawn.
 * Returns the number of points drawn.
 */
export function drawPercentChart(host, points, {
  windowSecs, maxGapSecs, series, label, emptyText = 'Collecting samples…',
}) {
  let chart = charts.get(host);
  if (!chart) {
    chart = build(host, series, label);
    charts.set(host, chart);
  }
  const p = chartPaths(points, { windowSecs, maxGapSecs });
  if (p.line !== chart.d.line) chart.line.setAttribute('d', (chart.d.line = p.line));
  if (p.area !== chart.d.area) chart.area.setAttribute('d', (chart.d.area = p.area));
  chart.empty.hidden = p.drawn > 0;
  if (chart.empty.textContent !== emptyText) chart.empty.textContent = emptyText;
  return p.drawn;
}
