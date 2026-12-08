// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  AREAS, DEFAULT_ROUTE, railAreas, plannedAreas, pages, parseRoute, matchScore, paletteItems,
} from '../js/areas.js';
import { windowLabel } from '../js/format.js';

test('planned areas never appear as navigation', () => {
  for (const area of railAreas()) assert.notEqual(area.status, 'planned', area.id);
  assert.deepEqual(railAreas().map((a) => a.id), ['chat', 'monitor', 'settings']);
  assert.ok(plannedAreas().every((a) => a.status === 'planned'));
  assert.equal(railAreas().length + plannedAreas().length, AREAS.length, 'every area is somewhere');
});

test('planned areas are listed in phase order with a phase number', () => {
  const phases = plannedAreas().map((a) => a.phase);
  assert.ok(phases.every(Number.isInteger));
  assert.deepEqual(phases, [...phases].sort((a, b) => a - b));
});

test('routes: known pages open, anything else falls back to Monitor', () => {
  assert.equal(parseRoute('#/monitor'), 'monitor');
  assert.equal(parseRoute('#/roadmap'), 'roadmap');
  assert.equal(parseRoute('#/Roadmap?x=1'), 'roadmap');
  assert.equal(parseRoute('#/chat'), 'chat');
  assert.equal(parseRoute('#/settings'), 'settings');
  assert.equal(parseRoute('#/models'), DEFAULT_ROUTE, 'planned areas are not routable');
  assert.equal(parseRoute('#/nope'), DEFAULT_ROUTE);
  assert.equal(parseRoute(''), DEFAULT_ROUTE);
  assert.equal(parseRoute(undefined), DEFAULT_ROUTE);
  assert.ok(pages().some((p) => p.id === 'roadmap'));
});

test('palette matching: in-order letters, word starts rank first', () => {
  assert.equal(matchScore('', 'anything'), 0);
  assert.equal(matchScore('xyz', 'Go to Monitor'), null);
  assert.ok(matchScore('mon', 'Go to Monitor') < matchScore('mon', 'Lemonade'));
  assert.equal(matchScore('rdm', 'Go to Roadmap') !== null, true);
});

test('palette lists pages, page actions, then planned areas', () => {
  const actions = [{ id: 'monitor:window:60', label: 'Monitor: show last minute', route: 'monitor' }];
  const all = paletteItems('', actions);
  assert.deepEqual(all.slice(0, 4).map((i) => i.id), ['go:chat', 'go:monitor', 'go:settings', 'go:roadmap']);
  assert.equal(all[4].kind, 'action');
  assert.ok(all.slice(5).every((i) => i.kind === 'planned' && i.route === 'roadmap'));
  assert.equal(paletteItems('chat', actions)[0].id, 'go:chat');
  assert.equal(paletteItems('models', actions)[0].id, 'planned:models');
  assert.equal(paletteItems('last minute', actions)[0].id, 'monitor:window:60');
  assert.deepEqual(paletteItems('qqqq', actions), []);
  assert.equal(paletteItems('mo', actions)[0].id, 'go:monitor', 'navigation wins ties');
  assert.equal(paletteItems('road', actions)[0].id, 'go:roadmap');
});

test('history window labels', () => {
  assert.equal(windowLabel(60), 'Last minute');
  assert.equal(windowLabel(300), 'Last 5 minutes');
  assert.equal(windowLabel(900), 'Last 15 minutes');
});
