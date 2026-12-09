// S6b: Settings search filtering (js/settings/searchfmt.js) and its place in the shortcut list.
// Run: node --test "app/ui/tests/*.test.js"
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { filterSettings, queryWords, matchRanges, resultText, fold, holdsAll } from '../js/settings/searchfmt.js';
import { shortcutList } from '../js/settings/interfacefmt.js';

const SECTIONS = [
  { id: 'general', label: 'General', cards: [
    { id: 'ci', title: 'Custom instructions', desc: 'Sent to the model at the start of every chat as its system prompt.', rows: [] },
    { id: 'about', title: 'About', desc: '', rows: [{ id: 'log', label: 'Log folder', help: 'Where Observatory writes its log' }] },
  ] },
  { id: 'interface', label: 'Interface', cards: [
    { id: 'look', title: 'Look', desc: '', rows: [
      { id: 'theme', label: 'Theme', help: 'Follow Windows, or always dark or light' },
      { id: 'size', label: 'Text size', help: 'Default: Default' },
      { id: 'density', label: 'Density', help: 'Comfortable or compact spacing' },
    ] },
    { id: 'keys', title: 'Keys', desc: '', rows: [{ id: 'send', label: 'Send key', help: 'Enter sends, or Ctrl+Enter sends' }] },
  ] },
  { id: 'data', label: 'Data', cards: [
    { id: 'trash', title: 'Trash', desc: 'Deleted chats stay here for 30 days.', rows: [
      { id: 'restore', label: 'Restore all', help: '' },
      { id: 'empty', label: 'Empty trash', help: 'Type EMPTY TRASH to confirm' },
    ] },
  ] },
];

test('queries are split into folded words, duplicates dropped', () => {
  assert.deepEqual(queryWords('  Send  KEY send '), ['send', 'key']);
  assert.deepEqual(queryWords(''), []);
  assert.equal(fold('Résumé'), 'resume');
  assert.equal(holdsAll(['Thème'], ['theme']), true);
});

test('a row matches by its label or description; other rows and cards are hidden', () => {
  const r = filterSettings(SECTIONS, 'density');
  assert.equal(r.total, 1);
  assert.deepEqual(r.sections, [{ id: 'interface', whole: false, cards: [{ id: 'look', whole: false, rows: ['density'] }] }]);
  const send = filterSettings(SECTIONS, 'ctrl+enter');
  assert.deepEqual(send.sections[0].cards[0].rows, ['send'], 'descriptions are searched too');
});

test('every word must be found; the card title counts for its rows', () => {
  assert.deepEqual(filterSettings(SECTIONS, 'trash restore').sections[0].cards[0].rows, ['restore']);
  assert.equal(filterSettings(SECTIONS, 'theme compact').total, 0, 'words from two different rows do not match');
});

test('a card or a whole section matches by its own title', () => {
  const ci = filterSettings(SECTIONS, 'system prompt');
  assert.deepEqual(ci.sections, [{ id: 'general', whole: false, cards: [{ id: 'ci', whole: true, rows: [] }] }]);
  const all = filterSettings(SECTIONS, 'interface');
  assert.equal(all.sections[0].whole, true);
  assert.deepEqual(all.sections[0].cards.map((c) => c.id), ['look', 'keys']);
  assert.equal(all.total, 2);
});

test('no query shows nothing filtered; no match says what to do', () => {
  assert.deepEqual(filterSettings(SECTIONS, '   '), { words: [], total: 0, sections: [] });
  const none = filterSettings(SECTIONS, 'xylophone');
  assert.equal(none.total, 0);
  assert.equal(resultText(none, 'xylophone'), 'No settings match “xylophone”. Try a shorter or different word, or press Esc to clear the search.');
  assert.equal(resultText(filterSettings(SECTIONS, 'theme'), 'theme'), '1 match in 1 section. Press Enter to go to the first, Esc to clear.');
  assert.match(resultText(filterSettings(SECTIONS, 'e'), 'e'), /^\d+ matches in 3 sections\./);
  assert.equal(resultText(none, ''), '');
});

test('highlight ranges cover every occurrence, merged, in the original text', () => {
  assert.deepEqual(matchRanges('Empty trash: type EMPTY TRASH', ['trash']), [[6, 11], [24, 29]]);
  assert.deepEqual(matchRanges('Send key', ['send', 'end']), [[0, 4]]);
  assert.deepEqual(matchRanges('Thème', ['theme']), [[0, 5]]);
  assert.deepEqual(matchRanges('', ['x']), []);
});

test('the shortcut list names the Settings search keys and Ctrl+F stays Find in a chat', () => {
  const groups = new Map(shortcutList());
  assert.deepEqual(groups.get('In Settings')[0], ['Ctrl+F / /', 'Search all settings']);
  assert.ok(groups.get('In a chat').some(([k, w]) => k === 'Ctrl+F' && /Find in this chat/.test(w)));
});
