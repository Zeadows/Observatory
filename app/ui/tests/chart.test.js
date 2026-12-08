// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only; only the pure geometry is tested)
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { chartPaths, W, H } from '../js/chart.js';

const opts = { windowSecs: 300, maxGapSecs: 2 };

test('empty history draws nothing', () => {
  assert.deepEqual(chartPaths([], opts), { line: '', area: '', drawn: 0 });
  assert.equal(chartPaths([[1, null], [0.5, null]], opts).drawn, 0);
});

test('newest point is at the right edge, 100 % at the top', () => {
  const p = chartPaths([[1, 0], [0, 100]], opts);
  assert.equal(p.drawn, 2);
  assert.equal(p.line, `M${W - 2},${H}L${W},0`);
  assert.equal(p.area, `M${W - 2},${H}L${W - 2},${H}L${W},0L${W},${H}Z`);
});

test('a gap splits the line and a lone point becomes a dot', () => {
  const p = chartPaths([[10, 50], [9.5, 50], [3, 20]], opts);
  assert.equal(p.drawn, 3);
  assert.equal((p.line.match(/M/g) || []).length, 2);
  assert.ok(p.line.endsWith('h0'), p.line);
  assert.equal((p.area.match(/Z/g) || []).length, 1, 'a lone point has no area');
});

test('values are clamped into the chart', () => {
  const p = chartPaths([[301, 150], [300, 120], [0.5, -5], [0, -5]], { windowSecs: 300, maxGapSecs: 400 });
  assert.equal(p.line, `M0,0L0,0L${W - 1},${H}L${W},${H}`);
});
