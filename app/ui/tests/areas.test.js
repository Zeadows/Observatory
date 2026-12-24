// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  AREAS, DEFAULT_ROUTE, railAreas, plannedAreas, pages, parseRoute, matchScore, paletteItems,
} from '../js/areas.js';
import { windowLabel } from '../js/format.js';

test('planned areas never appear as navigation', () => {
  for (const area of railAreas()) assert.notEqual(area.status, 'planned', area.id);
  assert.deepEqual(railAreas().map((a) => a.id), ['chat', 'models', 'library', 'labs', 'monitor', 'settings']);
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
  assert.equal(parseRoute('#/models'), 'models');
  assert.equal(parseRoute('#/agents'), DEFAULT_ROUTE, 'planned areas are not routable');
  assert.equal(parseRoute('#/nope'), DEFAULT_ROUTE);
  assert.equal(parseRoute(''), DEFAULT_ROUTE);
  assert.equal(parseRoute(undefined), DEFAULT_ROUTE);
  assert.ok(pages().some((p) => p.id === 'roadmap'));
});

test('palette matching: in-order letters, word starts rank first', () => {
  assert.equal(matchScore('', 'anything'), 0);
  assert.equal(matchScore('xyz', 'Go to Monitor'), null);
  assert.ok(matchScore('mon', 'Go to Monitor') !== null);
  // Letters inside another word do not count: "mon" is not in "Lemonade" as far as the palette goes.
  assert.equal(matchScore('mon', 'Lemonade'), null);
  assert.equal(matchScore('rdm', 'Go to Roadmap') !== null, true);
});

test('palette matching: word prefixes rank above word-anchored letters; scattered letters miss', () => {
  // Tier 0: the query starts the text or one of its words.
  assert.equal(matchScore('chat', 'Chat'), 0);
  assert.ok(matchScore('last minute', 'Monitor: show last minute') < 1);
  // Tier 1: every query word starts a later word, in order.
  const t1 = matchScore('show min', 'Monitor: show last minute');
  assert.ok(t1 >= 1 && t1 < 2, `tier 1, got ${t1}`);
  assert.equal(matchScore('min show', 'Monitor: show last minute'), null, 'words must come in order');
  // Tier 2: initials and letters that stay inside a word.
  const t2 = matchScore('gtm', 'Go to Monitor');
  assert.ok(t2 >= 2 && t2 < 3, `tier 2, got ${t2}`);
  assert.ok(matchScore('rdm', 'Roadmap') >= 2);
  // Too loose before: letters picked from the middle of unrelated words.
  assert.equal(matchScore('chat', 'Clear the attachments'), null);
  assert.equal(matchScore('set', 'Reset switches'), null);
  assert.equal(matchScore('ab', 'Lab'), null);
  // A prefix beats initials, an earlier word beats a later one, fewer skipped letters win.
  assert.ok(matchScore('mo', 'Models') < matchScore('mo', 'Go to Monitor'));
  assert.ok(matchScore('mo', 'Go to Monitor') < matchScore('mdl', 'Models'));
  assert.ok(matchScore('rdmp', 'Roadmap') < matchScore('rmp', 'Roadmap'));
  // Case, extra spaces and punctuation in the text do not matter.
  assert.equal(matchScore('  GO   to ', 'Go to Chat'), 0);
  assert.equal(matchScore('ownership', 'Rust ownership, explained simply'), 0.01);
});

test('palette drops scattered-letter hits and keeps word-anchored ones', () => {
  const actions = [
    { id: 'a:loose', label: 'Clear the attachments', route: 'chat' },
    { id: 'a:initials', label: 'Copy whole answer text', route: 'chat' },
    { id: 'a:also', label: 'Chat: copy whole answer', route: 'chat' },
  ];
  const ids = paletteItems('cwa', actions).map((i) => i.id);
  assert.deepEqual(ids.filter((i) => i.startsWith('a:')), ['a:initials', 'a:also']);
  assert.equal(paletteItems('copy whole', actions)[0].id, 'a:initials');
  assert.ok(!paletteItems('chat', actions).some((i) => i.id === 'a:loose'));
});

test('palette lists pages, page actions, then planned areas', () => {
  const actions = [{ id: 'monitor:window:60', label: 'Monitor: show last minute', route: 'monitor' }];
  const all = paletteItems('', actions);
  assert.deepEqual(all.slice(0, 8).map((i) => i.id), ['go:chat', 'go:models', 'go:library', 'go:labs', 'go:monitor', 'go:settings', 'go:workflows', 'go:roadmap']);
  assert.equal(all[8].kind, 'action');
  assert.ok(all.slice(9).every((i) => i.kind === 'planned' && i.route === 'roadmap'));
  assert.equal(paletteItems('chat', actions)[0].id, 'go:chat');
  assert.equal(paletteItems('models', actions)[0].id, 'go:models');
  assert.equal(paletteItems('last minute', actions)[0].id, 'monitor:window:60');
  assert.deepEqual(paletteItems('qqqq', actions), []);
  assert.equal(paletteItems('mon', actions)[0].id, 'go:monitor', 'navigation wins ties');
  assert.equal(paletteItems('road', actions)[0].id, 'go:roadmap');
});

test('history window labels', () => {
  assert.equal(windowLabel(60), 'Last minute');
  assert.equal(windowLabel(300), 'Last 5 minutes');
  assert.equal(windowLabel(900), 'Last 15 minutes');
});

test('hidden Labs is excluded from navigation, routes and palette results', () => {
  assert.ok(railAreas().some((area) => area.id === 'labs'));
  assert.ok(!railAreas(false).some((area) => area.id === 'labs'));
  assert.equal(parseRoute('#/labs'), 'labs');
  assert.equal(parseRoute('#/labs', false), DEFAULT_ROUTE);
  assert.ok(!paletteItems('labs', [], [], false).some((item) => item.route === 'labs'));
});

test('Workflows is a page under Labs, gone with Labs or its own switch', () => {
  assert.equal(parseRoute('#/workflows'), 'workflows');
  assert.equal(parseRoute('#/workflows', false), DEFAULT_ROUTE);
  assert.equal(parseRoute('#/workflows', true, false), DEFAULT_ROUTE);
  assert.ok(!railAreas().some((area) => area.id === 'workflows'));
  const finds = (labs, workflows) => paletteItems('workflows', [{ id: 'wf-new', label: 'Workflows: new workflow', route: 'workflows' }], [], labs, workflows)
    .filter((item) => item.route === 'workflows').length;
  assert.ok(finds(true, true) >= 2);
  assert.equal(finds(true, false), 0);
  assert.equal(finds(false, true), 0);
});
