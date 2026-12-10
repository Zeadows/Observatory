// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// Settings > Usage and Settings > Data, DOM-free parts (settings/datafmt.js).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  durationText, folderText, measuredText, modelRows, reportHeadline, partSummary, partFiles,
  settingsSummary, settingsRows, hasWork, ACTION_TEXT, ACTION_DONE,
} from '../js/settings/datafmt.js';

test('long durations read as seconds, minutes or hours', () => {
  assert.equal(durationText(1500), '1.5 s');
  assert.equal(durationText(12_300), '12 s');
  assert.equal(durationText(75_000), '1 min 15 s');
  assert.equal(durationText(120_000), '2 min');
  assert.equal(durationText(7_380_000), '2 h 3 min');
  assert.equal(durationText(3_600_000), '1 h');
  assert.equal(durationText(-1), '–');
  assert.equal(durationText(undefined), '–');
});

test('folders say how big they are, or that nothing is stored yet', () => {
  assert.equal(folderText({ exists: false, bytes: 0, files: 0 }), 'Not there (nothing stored yet)');
  assert.equal(folderText({ exists: true, bytes: 2_500_000, files: 1 }), '2.4 MiB · 1 file');
  assert.equal(folderText({ exists: true, bytes: 512, files: 3 }), '512 bytes · 3 files');
  assert.equal(folderText(null), 'unknown');
});

test('the measured line says whether the numbers came from the one-minute cache', () => {
  const at = '2026-12-09T10:00:00.000Z';
  assert.match(measuredText({ measured_at: at, from_cache: false, age_seconds: 0 }), /^Measured just now/);
  const cached = measuredText({ measured_at: at, from_cache: true, age_seconds: 42, cache_seconds: 60 });
  assert.match(cached, /^Measured 42 s ago/);
  assert.match(cached, /kept for 60 s/);
  assert.equal(measuredText(null), '');
});

test('model rows show totals and say what was not counted', () => {
  const rows = Object.fromEntries(modelRows({
    model: 'm', replies: 5, counted: 3, stopped: 1, failed: 1, chats: 2, prompt_tokens: 1200, output_tokens: 300,
    eval_ms: 6000, total_ms: 9000, tokens_per_sec: 50,
  }));
  assert.equal(rows['Replies saved'], '5 in 2 chats');
  assert.equal(rows['Tokens read'], '1,200');
  assert.equal(rows['Average speed'], '50 tokens a second');
  assert.equal(rows['Not counted'], "1 stopped · 1 failed · 2 without Ollama's counts");
  const clean = Object.fromEntries(modelRows({ model: 'm', replies: 1, counted: 1, chats: 1, prompt_tokens: 1, output_tokens: 1, eval_ms: 0, total_ms: 0, tokens_per_sec: null }));
  assert.equal(clean['Not counted'], undefined);
  assert.equal(clean['Average speed'], '–');
});

const part = (over = {}) => ({
  folder: 'X:\\local\\chats', found: true, error: null, imported: [], existing: [], damaged: [], ignored: [], ...over,
});
const report = (over = {}) => ({
  source: 'X:\\local',
  dry_run: true,
  winner: 'observatory',
  chats: part({ imported: ['a.json', 'b.json'], existing: ['c.json'], damaged: [{ file: 'd.json', reason: 'not valid JSON' }] }),
  uploads: part({ folder: 'X:\\local\\uploads', imported: ['u1'], unsent: ['u2'], ignored: ['notes.txt'], bytes: 1000 }),
  settings: { file: 'X:\\local\\settings.json', found: true, error: null, written: false, changes: [
    { key: 'theme', label: 'Theme', action: 'import', detail: 'LOCAL: dark · here: system' },
    { key: 'model', label: 'Default model', action: 'keep', detail: 'LOCAL: a · here: b' },
    { key: 'showReasoning', label: 'Show reasoning', action: 'same', detail: 'LOCAL: on · here: on' },
  ] },
  totals: { imported: 4, existing: 1, damaged: 1 },
  ...over,
});

test('the report headline and part lines count what happened', () => {
  assert.equal(reportHeadline(report()), '4 would be imported · 1 already here · 1 damaged');
  assert.equal(reportHeadline(report({ dry_run: false, totals: { imported: 0, existing: 5, damaged: 0 } })), '0 imported · 5 already here');
  assert.equal(partSummary(report().chats, 'chats'), '2 chats · 1 already here · 1 damaged');
  assert.equal(partSummary(report().uploads, 'uploads'), '1 file · 0 already here · 1 never sent · 1 other item ignored');
  assert.equal(partSummary(part({ found: false }), 'chats'), 'None found (no chats folder)');
  assert.equal(partSummary(part({ error: 'could not be listed' }), 'uploads'), "Couldn't be read: could not be listed");
});

test('every file is listed with what happened to it', () => {
  const files = partFiles(report().chats, true);
  assert.deepEqual(files.map((f) => [f.file, f.status]), [['a.json', 'imported'], ['b.json', 'imported'], ['c.json', 'existing'], ['d.json', 'damaged']]);
  assert.equal(files[0].reason, 'Will be copied');
  assert.equal(partFiles(report().chats, false)[0].reason, 'Copied');
  assert.equal(files[3].reason, 'Not copied: not valid JSON');
  const up = partFiles(report().uploads, true);
  assert.deepEqual(up.map((f) => f.status), ['imported', 'unsent', 'ignored']);
  assert.deepEqual(partFiles(part({ found: false }), true), []);
});

test('settings rows name each key, what happens and both values; conflicts are marked', () => {
  const r = report();
  assert.equal(settingsSummary(r.settings, true), '1 setting to change · 1 conflict · 1 already the same');
  const rows = settingsRows(r.settings, true);
  assert.deepEqual(rows.map((x) => [x.label, x.text, x.conflict]), [
    ['Theme', ACTION_TEXT.import, false],
    ['Default model', ACTION_TEXT.keep, true],
    ['Show reasoning', ACTION_TEXT.same, false],
  ]);
  assert.equal(settingsRows(r.settings, false)[0].text, ACTION_DONE.import);
  assert.equal(settingsSummary({ found: false, changes: [] }, true), 'None found (no settings.json)');
  assert.equal(settingsSummary({ found: true, error: 'damaged: not valid JSON', changes: [] }, true), 'settings.json damaged: not valid JSON');
  assert.equal(hasWork(r), true);
  assert.equal(hasWork(report({ totals: { imported: 0, existing: 3, damaged: 0 } })), false);
});
