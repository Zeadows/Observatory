// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// Settings > Usage, DOM-free parts (settings/datafmt.js).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  durationText, folderText, measuredText, modelRows, repliesSourceText, isIncomplete, cellText, unansweredText,
  speedText, speedCell,
} from '../js/settings/datafmt.js';

test('F9: speed and writing time say what they leave out, never a precise wrong number', () => {
  // The review's case: 100 tokens over two requests, only one (50 tokens) with 1 s of writing.
  const m = {
    model: 'm', replies: 1, counted: 1, requests: 2, chats: 1, prompt_tokens: 10, output_tokens: 100,
    eval_ms: 1000, total_ms: 2700, input_unmeasured: 0, output_unmeasured: 0, time_unmeasured: 0,
    eval_unmeasured: 1, speed_left_out: 1, speed_approximate: 0, unmeasured_replies: 0, tokens_per_sec: 50,
  };
  const rows = Object.fromEntries(modelRows(m));
  assert.equal(rows['Average speed'], '50 tokens a second · 1 request without a writing time left out');
  assert.equal(rows['Time writing'], '1.0 s · 1 request not measured');
  assert.equal(rows['Time in Ollama'], '2.7 s');
  assert.ok(isIncomplete(m));
  assert.equal(speedCell(m), '50 (incomplete)');
  // Older totals that can't be paired: approximate, and marked.
  const old = { ...m, eval_unmeasured: undefined, speed_left_out: 0, speed_approximate: 2, tokens_per_sec: 100 };
  assert.equal(speedText(old), 'about 100 tokens a second · approximate: 2 older replies saved only totals for several requests');
  assert.equal(speedCell(old), '~100');
  assert.equal(Object.fromEntries(modelRows(old))['Time writing'], '1.0 s', 'falls back to the total-time count');
  assert.ok(isIncomplete(old));
  // Nothing to pair at all.
  assert.equal(speedText({ tokens_per_sec: null, speed_left_out: 3 }), '– · 3 requests sent no writing time');
  assert.equal(speedText({ tokens_per_sec: 40 }), '40 tokens a second');
  assert.equal(speedCell({ tokens_per_sec: 40 }), '40');
});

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
  assert.equal(rows['Outcome'], '3 finished · 1 stopped · 1 failed');
  assert.equal(rows['Not counted'], "2 replies without Ollama's counts");
  const clean = Object.fromEntries(modelRows({ model: 'm', replies: 1, counted: 1, chats: 1, prompt_tokens: 1, output_tokens: 1, eval_ms: 0, total_ms: 0, tokens_per_sec: null }));
  assert.equal(clean['Not counted'], undefined);
  assert.equal(clean['Average speed'], '–');
});

test('model rows count every request, earlier versions and flag older replies (M1)', () => {
  const rows = Object.fromEntries(modelRows({
    model: 'm', replies: 4, completed: 3, stopped: 1, failed: 0, counted: 4, legacy: 1, hidden: 1,
    requests: 9, chats: 1, prompt_tokens: 4500, output_tokens: 90, eval_ms: 900, total_ms: 1800, tokens_per_sec: 100,
  }));
  assert.equal(rows['Outcome'], '3 finished · 1 stopped');
  assert.equal(rows['Requests to Ollama'], '9');
  assert.match(rows['Earlier versions'], /^1 reply not shown/);
  assert.match(rows['Older replies'], /^1 reply saved before every request was recorded.*may be low$/);
  assert.equal(rows['Not counted'], undefined);
  assert.equal(rows['Summaries'], undefined);
  const withSummaries = Object.fromEntries(modelRows({ model: 'm', replies: 1, counted: 1, summaries: 2, requests: 3, chats: 1, prompt_tokens: 1, output_tokens: 1, eval_ms: 0, total_ms: 0 }));
  assert.match(withSummaries['Summaries'], /^2 summaries written to compact chats, counted too/);
  assert.equal(withSummaries['Requests to Ollama'], '3');
});

test('the source line says when totals are incomplete and what was skipped (M2)', () => {
  const ok = repliesSourceText({ complete: true, chat_files: 2, folder: 'D:/data/chats', damaged_files: 0 });
  assert.match(ok, /^Added up from the counts/);
  assert.ok(ok.endsWith('2 chat files in D:/data/chats.'), ok);
  const partial = repliesSourceText({
    complete: false, chat_files: 3, folder: 'f', damaged_files: 1, too_large_files: 1, unreadable_files: 1,
  });
  assert.match(partial, /^Incomplete\. /);
  assert.match(partial, /1 damaged file, 1 oversized file, 1 unreadable file skipped\.$/);
});

test('counts Ollama did not send are "not measured", never zero, and totals say incomplete', () => {
  // Two requests answered; the second (a stopped reply) came back with no counts.
  const m = {
    model: 'm', replies: 1, counted: 1, stopped: 1, completed: 0, requests: 2, chats: 1, prompt_tokens: 900,
    output_tokens: 40, eval_ms: 400, total_ms: 800, input_unmeasured: 1, output_unmeasured: 1, time_unmeasured: 1,
    unmeasured_replies: 0, elapsed_ms: 6000, elapsed_replies: 1,
  };
  const rows = Object.fromEntries(modelRows(m));
  assert.equal(rows['Tokens read'], '900 · 1 request not measured');
  assert.equal(rows['Tokens written'], '40 · 1 request not measured');
  assert.equal(rows['Time in Ollama'], '0.8 s · 1 request not measured');
  // Model time and the whole reply's time are separate.
  assert.equal(rows['Reply time, tools included'], '6.0 s');
  assert.equal(rows['Not counted'], undefined);
  assert.ok(isIncomplete(m));
  assert.equal(cellText('900', 1), '900 (incomplete)');
  assert.equal(cellText('900', 0), '900');
  const source = repliesSourceText({ complete: true, chat_files: 1, folder: 'f', totals: m });
  assert.match(source, /^Incomplete\. /);
  assert.match(source, /incomplete, not zero\.$/);
  // Measured in full: no warning.
  const full = { ...m, input_unmeasured: 0, output_unmeasured: 0, time_unmeasured: 0 };
  assert.ok(!isIncomplete(full));
  assert.doesNotMatch(repliesSourceText({ complete: true, chat_files: 1, folder: 'f', totals: full }), /Incomplete/);
  // A reply refused before sending isn't an unknown; older answers without the field still are.
  assert.ok(!isIncomplete({ ...full, replies: 2, unmeasured_replies: 0 }));
  assert.ok(isIncomplete({ replies: 2, counted: 1 }));
  // Summaries' times aren't saved: the rows say the times leave them out.
  assert.match(Object.fromEntries(modelRows({ ...full, summaries: 1 }))['Summaries'], /times leave them out$/);
  // Older replies without a whole-reply time are named.
  assert.match(Object.fromEntries(modelRows({ ...full, replies: 3 }))['Reply time, tools included'], /2 older replies not included$/);
});

test('replies Ollama never answered are said plainly, not as incomplete totals', () => {
  const m = {
    replies: 3, counted: 1, prompt_tokens: 10, output_tokens: 5, eval_ms: 100, total_ms: 200,
    input_unmeasured: 0, output_unmeasured: 0, time_unmeasured: 0, unmeasured_replies: 0, unanswered_replies: 2,
  };
  assert.ok(!isIncomplete(m));
  assert.equal(unansweredText(m), '2 replies got no answer from Ollama, so they have no counts to add.');
  assert.equal(unansweredText({ ...m, unanswered_replies: 1 }), '1 reply got no answer from Ollama, so it has no counts to add.');
  assert.equal(unansweredText({ ...m, unanswered_replies: 0 }), '');
  const source = repliesSourceText({ complete: true, chat_files: 1, folder: 'f', totals: m });
  assert.doesNotMatch(source, /Incomplete/);
  assert.match(source, /2 replies got no answer from Ollama/);
  assert.ok(modelRows(m).some(([k, v]) => k === 'No answer' && /no answer/.test(v)));
});
