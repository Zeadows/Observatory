// S6b: the screen-reader announcer (js/announce.js) is rate-limited, the reply milestones
// (js/announcefmt.js) are said once each, and error text is plain (js/errorfmt.js).
// Run: node --test "app/ui/tests/*.test.js"
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createAnnouncer, announce, POLITE_GAP_MS, ASSERTIVE_GAP_MS, REPEAT_MS, MAX_QUEUE } from '../js/announce.js';
import { createTurnAnnouncements, askAnnouncement, progressMilestone } from '../js/announcefmt.js';
import { newTurn, applyEvent } from '../js/chat/stream.js';
import { plainError, cleanErrorText, aliasPaths, failedTo, errorDetails, INTERNAL_ERROR } from '../js/errorfmt.js';
import { errorText } from '../js/chat/chatfmt.js';
import { gpuView, historyErrorText } from '../js/format.js';

/** A fake clock with timers, so the limiter can be stepped through without waiting. */
function fakeTime() {
  let t = 0;
  let timers = [];
  let next = 1;
  return {
    now: () => t,
    setTimer(fn, ms) { const id = next++; timers.push({ id, at: t + ms, fn }); return id; },
    clearTimer(id) { timers = timers.filter((x) => x.id !== id); },
    advance(ms) {
      const end = t + ms;
      for (;;) {
        timers.sort((a, b) => a.at - b.at);
        const due = timers[0];
        if (!due || due.at > end) break;
        timers.shift();
        t = due.at;
        due.fn();
      }
      t = end;
    },
  };
}

function limiter() {
  const clock = fakeTime();
  const said = [];
  const a = createAnnouncer({ write: (p, text) => said.push([clock.now(), p, text]), ...clock });
  return { a, said, clock };
}

test('a stream of updates is spaced out: one polite message per gap, newest kept, queue capped', () => {
  const { a, said, clock } = limiter();
  assert.equal(a.say('Reply started.'), true);
  for (let i = 1; i <= 20; i++) a.say(`Update ${i}`); // a flood within the same moment
  assert.equal(said.length, 1, 'only the first is said at once');
  assert.deepEqual(a.queued(), ['Update 18', 'Update 19', 'Update 20'], `at most ${MAX_QUEUE} wait; the oldest are dropped`);
  clock.advance(POLITE_GAP_MS * 10);
  assert.deepEqual(said.map(([, , t]) => t), ['Reply started.', 'Update 18', 'Update 19', 'Update 20']);
  for (let i = 1; i < said.length; i++) assert.ok(said[i][0] - said[i - 1][0] >= POLITE_GAP_MS, 'never closer than the gap');
});

test('the same words again soon are dropped; later they are said again', () => {
  const { a, said, clock } = limiter();
  a.say('Chat moved to the trash.');
  assert.equal(a.say('Chat moved to the trash.'), false);
  clock.advance(REPEAT_MS - 1);
  assert.equal(a.say('Chat moved to the trash.'), false);
  clock.advance(2);
  assert.equal(a.say('Chat moved to the trash.'), true);
  assert.equal(said.length, 2);
});

test('a keyed message replaces its queued older version (retry 2 of 3 → 3 of 3)', () => {
  const { a, said, clock } = limiter();
  a.say('Reply started.');
  a.say('Ollama is busy, retrying (2 of 3)…', { key: 'retry' });
  a.say('Ollama is busy, retrying (3 of 3)…', { key: 'retry' });
  assert.deepEqual(a.queued(), ['Ollama is busy, retrying (3 of 3)…']);
  clock.advance(POLITE_GAP_MS);
  assert.equal(said.at(-1)[2], 'Ollama is busy, retrying (3 of 3)…');
});

test('assertive messages have their own, shorter gap and do not wait behind polite ones', () => {
  const { a, said, clock } = limiter();
  a.say('Reply started.');
  a.say('Something polite.');
  a.say('Reply failed. Ollama stopped.', { priority: 'assertive' });
  assert.deepEqual(said.map(([, p, t]) => [p, t]), [['polite', 'Reply started.'], ['assertive', 'Reply failed. Ollama stopped.']]);
  a.say('A second failure.', { priority: 'assertive' });
  clock.advance(ASSERTIVE_GAP_MS);
  assert.equal(said.at(-1)[2], 'A second failure.');
  assert.equal(said.at(-1)[0], ASSERTIVE_GAP_MS);
});

test('blank text is ignored, and without a page announce() does nothing', () => {
  const { a, said } = limiter();
  assert.equal(a.say('   '), false);
  assert.equal(a.say(null), false);
  assert.equal(said.length, 0);
  assert.equal(announce('No document in node'), false);
});

function run(events, opts) {
  const turn = newTurn(0);
  const say = createTurnAnnouncements();
  const out = [];
  for (const ev of events) {
    const s = say(turn, applyEvent(turn, ev, 0), opts);
    if (s) out.push([s.priority, s.text]);
  }
  return out;
}

test('a reply is announced at its milestones only, never word by word', () => {
  const words = Array.from({ length: 50 }, (_, i) => ({ type: 'text_delta', text: `w${i} ` }));
  const out = run([{ type: 'start', chat: { id: 'c' } }, ...words, { type: 'turn_finished', reason: 'completed' }, { type: 'saved', message: {} }]);
  assert.deepEqual(out, [['polite', 'Reply started.'], ['polite', 'Reply finished.']]);
});

test('retries, failures, overflow, stop and save failures each say what happened', () => {
  assert.deepEqual(run([
    { type: 'start' },
    { type: 'retry', attempt: 2, max_attempts: 3, message: 'Ollama is busy, retrying (2 of 3)…' },
    { type: 'retry', attempt: 3, max_attempts: 3, message: 'Ollama is busy, retrying (3 of 3)…' },
    { type: 'error', message: 'Ollama stopped answering. (os error 10054)' },
    { type: 'turn_finished', reason: 'failed' },
  ]), [
    ['polite', 'Reply started.'],
    ['polite', 'Ollama is busy, retrying (2 of 3)…'],
    ['polite', 'Ollama is busy, retrying (3 of 3)…'],
    ['assertive', 'Reply failed. Ollama stopped answering.'],
  ]);
  const overflow = run([{ type: 'start' }, { type: 'error', message: 'too long', overflow: { needed: 9000, available: 8192 } }, { type: 'turn_finished', reason: 'failed' }]);
  assert.equal(overflow.length, 2);
  assert.match(overflow[1][1], /too long for the model’s context, so nothing was sent/);
  assert.equal(overflow[1][0], 'assertive');
  assert.deepEqual(run([{ type: 'start' }, { type: 'turn_finished', reason: 'cancelled' }]).at(-1),
    ['polite', 'Reply stopped. What it wrote so far is kept.']);
  assert.deepEqual(run([{ type: 'start' }, { type: 'save_failed', reason: 'The disk is full.' }]).at(-1),
    ['assertive', 'Reply not saved. The disk is full.']);
});

test('a reply in a chat that is not on screen names the chat and skips "started"', () => {
  assert.deepEqual(run([{ type: 'start' }, { type: 'turn_finished', reason: 'completed' }], { title: 'Rust ownership', shown: false }),
    [['polite', 'Reply in “Rust ownership” finished.']]);
});

test('ask cards and import progress have plain announcements; progress only at milestones', () => {
  assert.match(askAnnouncement('Read a file'), /asking to look something up \(Read a file\)\. Allow or deny/);
  const marks = new Set();
  const said = [];
  for (let done = 0; done <= 40; done++) {
    const m = progressMilestone({ phase: 'chats', done, total: 40 });
    if (!marks.has(m.mark)) { marks.add(m.mark); said.push(m.text); }
  }
  assert.deepEqual(said, ['Chats: 0 of 40 done.', 'Chats: 10 of 40 done.', 'Chats: 20 of 40 done.', 'Chats: 30 of 40 done.', 'Chats: 40 of 40 done.']);
  assert.equal(progressMilestone({ phase: 'backup' }).text, 'Backing up your data before the import.');
  assert.equal(progressMilestone(null), null);
});

test('error text: Rust debug, os error codes, stack and panic lines never reach the page', () => {
  assert.equal(cleanErrorText('Couldn\'t save the chat: Access is denied. (os error 5)'), 'Couldn\'t save the chat: Access is denied.');
  assert.equal(cleanErrorText('Couldn\'t read: Os { code: 2, kind: NotFound, message: "The system cannot find the file specified." }'),
    'Couldn\'t read: The system cannot find the file specified.');
  assert.equal(cleanErrorText('The chat task failed: task 7 panicked\nstack backtrace:\n   0: 0x7ff6 - std::panicking'), 'The chat task failed: task 7 panicked');
  assert.equal(cleanErrorText('Bad thing\n    at foo (main.js:1:2)'), 'Bad thing');
  assert.equal(cleanErrorText('called `Result::unwrap()` on an `Err` value: disk full'), 'disk full');
  assert.ok(cleanErrorText('x'.repeat(1000)).length <= 400);
});

test('error text: sentences starting with "At" are not mistaken for stack frames', () => {
  assert.equal(plainError('At least one folder is needed.'), 'At least one folder is needed.');
  assert.equal(plainError('At most 8 lookups per reply.'), 'At most 8 lookups per reply.');
  assert.equal(plainError('Saved.\nAt least one folder is needed.'), 'Saved. At least one folder is needed.');
  assert.equal(plainError('Check the model\nat the top of the page.'), 'Check the model at the top of the page.');
  // Real frames still go, in both shapes, as do Rust's backtrace frames.
  assert.equal(cleanErrorText('Bad thing\n    at Object.run (file:///app/main.js:12:5)\n    at main.js:1:2'), 'Bad thing');
  assert.equal(cleanErrorText('Bad thing\n    at file:///app/main.js:12:5'), 'Bad thing');
  assert.equal(cleanErrorText('Bad thing\n             at /rustc/abc/library/std/src/panicking.rs:595:5'), 'Bad thing');
  assert.equal(cleanErrorText('Bad thing\n    at Array.forEach (<anonymous>)'), 'Bad thing');
});

test('error text: a message cut at 400 characters keeps its whole text for "Show details"', () => {
  const long = `Couldn't read the file: ${'very long reason '.repeat(40)}end of it.`;
  const shown = plainError(long);
  assert.ok(shown.length <= 400 && shown.endsWith('…'));
  const banner = `The Settings page failed to start. ${shown} Reload the window.`;
  const whole = long.replace(/\s+/g, ' ').trim();
  assert.equal(errorDetails(banner), `The Settings page failed to start. ${whole} Reload the window.`);
  assert.equal(errorDetails(shown), whole);
  assert.equal(errorDetails('A short error.'), null, 'nothing was cut');
  assert.equal(errorDetails('Waiting…'), null, 'an ellipsis alone is not a cut error');
});

test('error text: the \\\\?\\ long-path prefix is stripped before folders are aliased', () => {
  assert.equal(aliasPaths('\\\\?\\C:\\Users\\zed\\Documents\\a.txt'), '%USERPROFILE%\\Documents\\a.txt');
  assert.equal(aliasPaths('Missing: \\\\?\\C:\\Users\\zed\\AppData\\Roaming\\x'), 'Missing: %APPDATA%\\x');
  assert.equal(plainError('Couldn\'t open \\\\?\\D:\\Models\\a.gguf'), 'Couldn\'t open D:\\Models\\a.gguf');
});

test('error text: profile folders are aliased as in the log (D19)', () => {
  assert.equal(aliasPaths('C:\\Users\\alex\\AppData\\Roaming\\com.zead.observatory\\chats'), '%APPDATA%\\com.zead.observatory\\chats');
  assert.equal(aliasPaths('c:/users/Some One/AppData/Local/Temp/x'), '%TEMP%/x');
  assert.equal(aliasPaths('Missing: C:\\Users\\zed is gone'), 'Missing: %USERPROFILE% is gone');
  assert.equal(aliasPaths('D:\\Users\\zed\\Documents\\notes.txt'), '%USERPROFILE%\\Documents\\notes.txt');
  assert.equal(aliasPaths('C:\\Users\\zed\\AppData\\Local\\Observatory'), '%LOCALAPPDATA%\\Observatory');
  assert.equal(aliasPaths('D:\\AI\\project'), 'D:\\AI\\project', 'other folders are the owner\'s own choice and stay');
  assert.equal(errorText('That folder is not allowed: C:\\Users\\zed\\.ssh'), 'That folder is not allowed: %USERPROFILE%\\.ssh');
});

test('error text: Linux home folders become ~ as in the log (S9)', () => {
  assert.equal(aliasPaths('/home/alex/.local/share/com.zead.observatory/chats'), '~/.local/share/com.zead.observatory/chats');
  assert.equal(aliasPaths('Missing: /home/alex is gone'), 'Missing: ~ is gone');
  assert.equal(aliasPaths('Couldn\'t open "/home/alex/notes.txt".'), 'Couldn\'t open "~/notes.txt".');
  assert.equal(aliasPaths('path=/root/.ollama/models'), 'path=~/.ollama/models');
  assert.equal(plainError('Could not read /home/alex/x (os error 13)'), 'Could not read ~/x');
  // Not a home folder: other places, and /home inside another path or word, stay.
  assert.equal(aliasPaths('/usr/share/ollama/.ollama/models'), '/usr/share/ollama/.ollama/models');
  assert.equal(aliasPaths('/srv/home/alex/x'), '/srv/home/alex/x');
  assert.equal(aliasPaths('/rooted/x'), '/rooted/x');
  assert.equal(aliasPaths('a/home/alex'), 'a/home/alex');
});

test('error text: a fault in the page\'s own code becomes one plain sentence with a next step', () => {
  assert.equal(plainError(new TypeError('Cannot read properties of undefined (reading \'id\')')), INTERNAL_ERROR);
  assert.match(INTERNAL_ERROR, /Try again\. If it keeps happening, the log file has the details/);
  assert.equal(plainError(''), 'Something went wrong. Try again.');
  assert.equal(plainError(undefined), 'Something went wrong. Try again.');
  assert.equal(plainError({ message: 'Ollama is not running.' }), 'Ollama is not running.');
  assert.equal(failedTo('load the chart history', 'The core is busy.'), 'Couldn\'t load the chart history. The core is busy.');
  assert.equal(failedTo('load the chart history'), 'Couldn\'t load the chart history.');
  assert.match(historyErrorText('x'), /^Couldn't load the chart history\. x The cards above still show live values/);
});

test('the VRAM card says why it is empty, like the GPU card', () => {
  assert.equal(gpuView({ state: 'unavailable', reason: 'nvidia-smi was not found.' }).vramDetail, 'No VRAM readings: nvidia-smi was not found.');
  assert.equal(gpuView({ state: 'unavailable' }).vramDetail, 'No VRAM readings: no GPU found');
  assert.equal(gpuView({ state: 'starting' }).vramDetail, 'Looking for an NVIDIA GPU');
});

test('Monitor card errors say what failed, why and that they retry by themselves', async () => {
  const { loadedErrorText } = await import('../js/pages/loadedfmt.js');
  assert.equal(loadedErrorText('Ollama is not running. (os error 10061)'),
    'Couldn\'t ask Ollama which models are loaded. Ollama is not running. If Ollama is not running, start it; this card checks again every 5 s.');
});

test('no page code puts a raw error object into text (S6b wording rules)', async () => {
  const { readdirSync, readFileSync } = await import('node:fs');
  const { join } = await import('node:path');
  const { fileURLToPath } = await import('node:url');
  const root = fileURLToPath(new URL('../js/', import.meta.url));
  const files = [];
  const walk = (dir) => {
    for (const d of readdirSync(dir, { withFileTypes: true })) {
      if (d.isDirectory()) walk(join(dir, d.name));
      else if (d.name.endsWith('.js') && !d.name.startsWith('selftest') && d.name !== 'errorfmt.js') files.push(join(dir, d.name)); // errorfmt is the cleaner
    }
  };
  walk(root);
  const raw = /\$\{\s*(?:err|error|e|reason)\s*\}|\$\{\s*(?:err|e)\.message\s*\}|\$\{\s*String\((?:err|e)\)\s*\}/;
  const offenders = files.filter((f) => raw.test(readFileSync(f, 'utf8'))).map((f) => f.slice(root.length));
  assert.deepEqual(offenders, [], 'pass errors through plainError / errorText / failedTo (js/errorfmt.js)');
});
