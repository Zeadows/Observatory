// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only; only the pure chart maths is tested)
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  bucketize, runsOf, niceStep, yDomain, nearestEntry, formatAgo, tickLabel,
} from '../js/chartmath.js';

test('few points pass through unchanged, nulls become gaps', () => {
  const { bucketSecs, entries } = bucketize([[2, 10], [1.5, null], [1, 30]], { windowSecs: 60, target: 100 });
  assert.equal(bucketSecs, 0);
  assert.deepEqual(entries, [
    { age: 2, mean: 10, min: 10, max: 10, n: 1 },
    null,
    { age: 1, mean: 30, min: 30, max: 30, n: 1 },
  ]);
});

test('points outside the window are dropped', () => {
  const { entries } = bucketize([[61, 5], [60, 6], [-1, 7], [0, 8]], { windowSecs: 60, target: 100 });
  assert.deepEqual(entries.map((e) => e.mean), [6, 8]);
});

test('dense history is bucketed to the target and keeps spikes in min–max', () => {
  // 15 min at 2 Hz = 1800 points, flat 10 % with one 90 % spike.
  const points = [];
  for (let i = 1800; i >= 1; i--) points.push([i / 2, i === 900 ? 90 : 10]);
  const { bucketSecs, entries } = bucketize(points, { windowSecs: 900, target: 300 });
  assert.equal(bucketSecs, 3);
  assert.equal(entries.length, 300);
  assert.ok(entries.every(Boolean));
  const spike = entries.find((e) => e.max === 90);
  assert.ok(spike, 'the spike survives as a bucket max');
  assert.ok(spike.mean < 90 && spike.min === 10);
  assert.equal(entries.reduce((s, e) => s + e.n, 0), 1800, 'every reading lands in one bucket');
  assert.ok(entries[0].age > entries[299].age, 'oldest first');
});

test('an empty stretch in bucketed history becomes a single gap', () => {
  const points = [];
  for (let i = 600; i >= 1; i--) if (i < 200 || i > 400) points.push([i, 50]);
  const { entries } = bucketize(points, { windowSecs: 600, target: 100 });
  assert.equal(entries.filter((e) => e === null).length, 1);
  assert.equal(runsOf(entries, 9).length, 2);
});

test('runs split at nulls and at time gaps', () => {
  const e = (age) => ({ age, mean: 1, min: 1, max: 1, n: 1 });
  assert.deepEqual(runsOf([], 2), []);
  const runs = runsOf([e(10), e(9.5), null, e(9), e(3), e(2.5)], 2);
  assert.deepEqual(runs.map((r) => r.map((x) => x.age)), [[10, 9.5], [9], [3, 2.5]]);
});

test('nice steps are 1, 2, 2.5 or 5 × 10^k', () => {
  assert.equal(niceStep(100, 4), 25);
  assert.equal(niceStep(10, 4), 2.5);
  assert.equal(niceStep(7, 3), 2.5);
  assert.equal(niceStep(3, 3), 1);
  assert.equal(niceStep(0), 1);
});

test('fixed scale is 0–100; fit hugs the data inside 0–100', () => {
  const e = (min, max) => ({ age: 1, mean: (min + max) / 2, min, max, n: 1 });
  assert.deepEqual(yDomain([e(10, 20)], { fit: false }), { lo: 0, hi: 100, ticks: [0, 50, 100] });
  assert.deepEqual(yDomain([null], { fit: true }), { lo: 0, hi: 100, ticks: [0, 50, 100] });

  const d = yDomain([e(40, 46), null, e(42, 44)], { fit: true });
  assert.ok(d.lo <= 40 && d.lo >= 30 && d.hi >= 46 && d.hi <= 56, JSON.stringify(d));
  assert.equal(d.ticks[0], d.lo);
  assert.equal(d.ticks[d.ticks.length - 1], d.hi);

  const flat = yDomain([e(0.2, 0.2)], { fit: true });
  assert.equal(flat.lo, 0, 'never below 0');
  assert.ok(flat.hi >= 0.4 && flat.hi <= 2, JSON.stringify(flat));

  // A steady line (memory, VRAM) still zooms in visibly: its small wiggles fill the chart.
  const steady = yDomain([e(47.3, 47.45)], { fit: true });
  assert.ok(steady.hi - steady.lo <= 1, JSON.stringify(steady));
  assert.ok(steady.lo <= 47.3 && steady.hi >= 47.45, JSON.stringify(steady));

  const top = yDomain([e(97, 99.5)], { fit: true });
  assert.equal(top.hi, 100, 'never above 100');
});

test('nearest entry respects the tolerance and skips gaps', () => {
  const e = (age) => ({ age, mean: 1, min: 1, max: 1, n: 1 });
  const entries = [e(10), null, e(5), e(4)];
  assert.equal(nearestEntry(entries, 6, 2), 2);
  assert.equal(nearestEntry(entries, 7.4, 2), -1);
  assert.equal(nearestEntry(entries, 100, Infinity), 0);
  assert.equal(nearestEntry([], 1, Infinity), -1);
});

test('ages and tick labels read plainly', () => {
  assert.equal(formatAgo(0.4), 'now');
  assert.equal(formatAgo(12), '12 s ago');
  assert.equal(formatAgo(134), '2 m 14 s ago');
  assert.equal(formatAgo(120), '2 m ago');
  assert.equal(formatAgo(840), '14 m ago');
  assert.equal(tickLabel(100), '100%');
  assert.equal(tickLabel(52.5), '52.5%');
});
