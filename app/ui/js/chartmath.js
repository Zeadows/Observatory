// Pure geometry and wording for the time charts. No DOM, so it runs under `node --test`.
//
// Points are [ageSecs, value|null] pairs, oldest first (largest age first). Charts draw age
// `windowSecs` at the left edge and age 0 ("now") at the right.

const finite = (v) => typeof v === 'number' && Number.isFinite(v);

/**
 * Reduces points to at most `target` entries so a line never has more vertices than the chart
 * has room for. Each entry is { age, mean, min, max, n } or null for a time with no reading.
 * When the points already fit, each point becomes its own entry (n = 1, min = max = mean).
 * Otherwise points are grouped into equal time buckets across the window: the line follows the
 * mean and the min–max range keeps short spikes visible.
 * Returns { entries, bucketSecs } (bucketSecs = 0 when not bucketed).
 */
export function bucketize(points, { windowSecs, target }) {
  const inWindow = points.filter(([age]) => finite(age) && age >= 0 && age <= windowSecs);
  if (inWindow.length <= target) {
    return {
      bucketSecs: 0,
      entries: inWindow.map(([age, v]) => (finite(v) ? { age, mean: v, min: v, max: v, n: 1 } : null)),
    };
  }
  const bucketSecs = windowSecs / target;
  const sums = new Map();
  for (const [age, v] of inWindow) {
    // Bucket 0 is the oldest (left). Ages exactly at the window edge fall in the first bucket.
    const index = Math.min(target - 1, Math.floor((windowSecs - age) / bucketSecs));
    let b = sums.get(index);
    if (!b) sums.set(index, (b = { sum: 0, n: 0, min: Infinity, max: -Infinity, seen: 0 }));
    b.seen += 1;
    if (!finite(v)) continue;
    b.sum += v;
    b.n += 1;
    b.min = Math.min(b.min, v);
    b.max = Math.max(b.max, v);
  }
  const indexes = [...sums.keys()].sort((a, b) => a - b);
  const entries = [];
  for (let k = 0; k < indexes.length; k++) {
    const i = indexes[k];
    if (k > 0 && i - indexes[k - 1] > 1) entries.push(null); // an empty stretch is a gap
    const b = sums.get(i);
    const age = windowSecs - (i + 0.5) * bucketSecs;
    entries.push(b.n ? { age, mean: b.sum / b.n, min: b.min, max: b.max, n: b.n } : null);
  }
  return { bucketSecs, entries };
}

/**
 * Splits entries into continuous runs for drawing: a run ends at a null entry or where two
 * neighbours are further apart in time than `maxGapSecs`.
 */
export function runsOf(entries, maxGapSecs) {
  const runs = [];
  let run = [];
  for (const e of entries) {
    if (!e) {
      if (run.length) runs.push(run);
      run = [];
      continue;
    }
    const last = run[run.length - 1];
    if (last && Math.abs(last.age - e.age) > maxGapSecs) {
      runs.push(run);
      run = [];
    }
    run.push(e);
  }
  if (run.length) runs.push(run);
  return runs;
}

/** A clean step (1, 2, 2.5 or 5 × 10^k) giving about `count` intervals over `span`. */
export function niceStep(span, count = 4) {
  if (!(span > 0)) return 1;
  const raw = span / count;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const norm = raw / mag;
  const step = norm <= 1 ? 1 : norm <= 2 ? 2 : norm <= 2.5 ? 2.5 : norm <= 5 ? 5 : 10;
  return step * mag;
}

/**
 * The vertical range. `fit: false` → the honest fixed 0–100 %. `fit: true` → the data's own
 * range, padded, at least `minSpan` points wide (small, so a steady line's wiggles show), snapped to clean steps and kept inside 0–100.
 * Returns { lo, hi, ticks } where ticks are the labelled guide values.
 */
export function yDomain(entries, { fit, minSpan = 0.5 }) {
  const fixed = { lo: 0, hi: 100, ticks: [0, 50, 100] };
  if (!fit) return fixed;
  let lo = Infinity;
  let hi = -Infinity;
  for (const e of entries) {
    if (!e) continue;
    lo = Math.min(lo, e.min);
    hi = Math.max(hi, e.max);
  }
  if (!finite(lo) || !finite(hi)) return fixed;
  const pad = Math.max((hi - lo) * 0.15, minSpan / 2);
  const mid = (lo + hi) / 2;
  let a = Math.min(lo - pad, mid - minSpan / 2);
  let b = Math.max(hi + pad, mid + minSpan / 2);
  const step = niceStep(b - a, 3);
  a = Math.max(0, Math.floor(a / step) * step);
  b = Math.min(100, Math.ceil(b / step) * step);
  if (b - a < step) b = Math.min(100, a + step);
  const ticks = [];
  for (let t = a; t <= b + step / 1e6; t += step) ticks.push(Math.round(t * 1000) / 1000);
  return { lo: a, hi: b, ticks };
}

/** Index of the entry nearest to `age`, or -1 if none is within `tolerance` seconds. */
export function nearestEntry(entries, age, tolerance) {
  let best = -1;
  let bestDist = Infinity;
  for (let i = 0; i < entries.length; i++) {
    const e = entries[i];
    if (!e) continue;
    const d = Math.abs(e.age - age);
    if (d < bestDist) {
      bestDist = d;
      best = i;
    }
  }
  return bestDist <= tolerance ? best : -1;
}

/** 0.4 → "now", 12 → "12 s ago", 134 → "2 m 14 s ago", 840 → "14 m ago". */
export function formatAgo(secs) {
  if (!finite(secs) || secs < 1) return 'now';
  const s = Math.round(secs);
  if (s < 60) return `${s} s ago`;
  const m = Math.floor(s / 60);
  const rest = s % 60;
  return m >= 10 || rest === 0 ? `${m} m ago` : `${m} m ${rest} s ago`;
}

/** Guide label for a percentage tick: 100 → "100%", 52.5 → "52.5%". */
export function tickLabel(v) {
  return `${Number.isInteger(v) ? v : v.toFixed(1)}%`;
}

/**
 * The scale's labels for a domain: [{ value, text, edge }]. The two ends (`edge`: "100%" at
 * the top and "0%" at the bottom, or the fitted range) are shown even at rest; the ones in
 * between only while hovering, focused or zoomed.
 */
export function guideLabels(domain) {
  return domain.ticks.map((value) => ({
    value,
    text: tickLabel(value),
    edge: value === domain.lo || value === domain.hi,
  }));
}
