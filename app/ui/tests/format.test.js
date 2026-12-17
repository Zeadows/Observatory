// Run: node --test app/ui/tests  (Node built-ins only)
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  DASH, percentValue, gibValue, memoryPercent, fill, freshness, segments, stats,
} from '../js/format.js';

const GIB = 1024 ** 3;

test('missing values render as a dash, never zero', () => {
  assert.equal(percentValue(null), DASH);
  assert.equal(percentValue(undefined), DASH);
  assert.equal(percentValue(NaN), DASH);
  assert.equal(gibValue(null), DASH);
  assert.equal(fill(null), null);
});

test('units match the Rust readings rules (GiB = 1024^3, one decimal)', () => {
  assert.equal(percentValue(42.5), '42.5');
  assert.equal(gibValue(16 * GIB), '16.0');
  assert.equal(gibValue(1e9), '0.9'); // 1 GB decimal is 0.93 GiB
  assert.equal(fill(150), 1);
  assert.equal(fill(-5), 0);
});

test('memory percent rejects impossible readings', () => {
  assert.equal(memoryPercent({ memory_used_bytes: 16 * GIB, memory_total_bytes: 64 * GIB }), 25);
  assert.equal(memoryPercent({ memory_used_bytes: 2, memory_total_bytes: 1 }), null);
  assert.equal(memoryPercent({ memory_used_bytes: 1, memory_total_bytes: 0 }), null);
  assert.equal(memoryPercent({}), null);
});

test('freshness: none, fresh, stale at 3 s', () => {
  assert.equal(freshness({ age_ms: null }).state, 'none');
  assert.equal(freshness({ age_ms: 400 }).text, 'Live', 'no ticking age while fresh');
  assert.equal(freshness({ age_ms: 400 }).age, 'Newest reading 0.4 s ago');
  assert.equal(freshness({ age_ms: 2999 }).state, 'fresh');
  assert.equal(freshness({ age_ms: 3000 }).state, 'stale');
});

test('segments break at missing values and time gaps (mirrors history::segments)', () => {
  const pts = [[10, 1], [9.5, 2], [9, null], [8.5, 3], [8, 4], [2, 5], [1.5, 6]];
  assert.deepEqual(segments(pts, 2), [
    [[10, 1], [9.5, 2]],
    [[8.5, 3], [8, 4]],
    [[2, 5], [1.5, 6]],
  ]);
});

test('stats ignore missing values', () => {
  assert.deepEqual(stats([[3, 10], [2, null], [1, 30], [0, 20]]), { min: 10, mean: 20, max: 30, samples: 3 });
  assert.equal(stats([[1, null]]), null);
});
