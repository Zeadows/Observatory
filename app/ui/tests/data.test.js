// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// Settings > Usage, DOM-free parts (settings/datafmt.js).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  durationText, folderText, measuredText, modelRows,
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
