// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// S8b: updates on the page. The modes and their defaults, the words for what a check sends
// (matching the core's constants), the status line and buttons for each state, the release
// notes as text, the one-time disclosure, and the page rules: only Observatory's own commands,
// never the updater plugin, notes shown before Download or Restart, a Reset for the mode.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';
import {
  UPDATE_MODES, DEFAULT_UPDATE_MODE, MODE_HELP, modeLabel, updatesOf, disclosureText, setupUpdateHelp,
  bytesText, percent, releaseDate, notesText, NOTES_MAX, releaseTitle, statusLine, checkedLine,
  updateActions, noticeFor, disclosureDue,
} from '../js/updatesfmt.js';

const ui = fileURLToPath(new URL('..', import.meta.url));
const read = (p) => readFileSync(join(ui, p), 'utf8');
const rust = (p) => readFileSync(join(ui, '..', 'src-tauri', 'src', p), 'utf8');

test('three modes, "Check and ask" by default, the same ids as the core', () => {
  assert.deepEqual(UPDATE_MODES.map(([id]) => id), ['ask', 'download', 'off']);
  assert.equal(DEFAULT_UPDATE_MODE, 'ask');
  assert.equal(modeLabel('ask'), 'Check and ask');
  assert.equal(modeLabel('download'), 'Check, download and ask to restart');
  assert.equal(modeLabel('off'), 'Off');
  for (const [id] of UPDATE_MODES) assert.ok(MODE_HELP[id].length > 40, id);
  // The core's list (observatory-chats settings) is the same three.
  const core = readFileSync(join(ui, '..', '..', 'crates', 'observatory-chats', 'src', 'settings.rs'), 'utf8');
  assert.match(core, /UPDATE_MODES: \[&str; 3\] = \["ask", "download", "off"\]/);
});

test('missing or odd saved values read as the defaults', () => {
  assert.deepEqual(updatesOf(null), { mode: 'ask', disclosed: false });
  assert.deepEqual(updatesOf({ updates: { mode: 'weekly', disclosed: 'yes' } }), { mode: 'ask', disclosed: false });
  assert.deepEqual(updatesOf({ updates: { mode: 'off', disclosed: true } }), { mode: 'off', disclosed: true });
});

test('the disclosure says the host, the file, what is sent and what is not, and the signature check', () => {
  const words = disclosureText('github.com').join(' ');
  assert.match(words, /github\.com/);
  assert.match(words, /latest\.json/);
  assert.match(words, /githubusercontent\.com/);
  assert.match(words, /IP address/);
  assert.match(words, /tauri-plugin-updater/);
  assert.match(words, /doesn’t send your chats, settings, files, an ID, or even which version/);
  assert.match(words, /signature/);
  assert.match(setupUpdateHelp(), /^Default: Check and ask\./);
  assert.match(MODE_HELP.off, /never contacts github\.com by itself/);
  // The words follow the code: the host and the program name are the core's.
  assert.match(rust('updates/mod.rs'), /pub const HOST: &str = "github\.com";/);
  assert.match(rust('updates/tests.rs'), /tauri-plugin-updater\/2\.10\.1/);
  // The endpoint has no placeholders, so no version, target or arch is sent.
  const endpoint = rust('updates/mod.rs').match(/pub const ENDPOINT: &str =\s*"([^"]+)"/)[1];
  assert.doesNotMatch(endpoint, /\{\{/);
  assert.match(endpoint, /\/latest\.json$/);
});

test('sizes, percentages and dates', () => {
  assert.equal(bytesText(1.25e6, 9.8e6), '1.3 MB of 9.8 MB');
  assert.equal(bytesText(5e5, null), '0.5 MB');
  assert.equal(percent(50, 200), 25);
  assert.equal(percent(500, 200), 100);
  assert.equal(percent(5, null), null);
  assert.equal(releaseDate('2026-12-09T10:00:00Z'), '9 December 2026');
  assert.equal(releaseDate('not a date'), '');
  assert.equal(releaseDate(null), '');
});

test('release notes are text, trimmed, cut when huge, never empty', () => {
  assert.equal(notesText('  Fixed things.\n'), 'Fixed things.');
  assert.equal(notesText(''), 'This release has no notes.');
  assert.equal(notesText(null), 'This release has no notes.');
  const long = notesText('x'.repeat(NOTES_MAX + 50));
  assert.ok(long.length < NOTES_MAX + 100);
  assert.match(long, /cut short/);
  assert.equal(releaseTitle({ version: '0.2.0', date: '2026-12-09T10:00:00Z' }), 'Observatory 0.2.0 (published 9 December 2026)');
  assert.equal(releaseTitle({ version: '0.2.0', date: null }), 'Observatory 0.2.0');
});

const release = { version: '0.2.0', notes: 'New things', date: null };
const st = (state, extra = {}) => ({ state, mode: 'ask', disclosed: true, current: '0.1.0', release: null, received: 0, total: null, reason: null, checkedAt: null, host: 'github.com', ...extra });

test('each state has a plain line and the right buttons', () => {
  assert.match(statusLine(st('idle', { mode: 'off' })), /Updates are off/);
  assert.match(statusLine(st('idle', { disclosed: false })), /told you what a check sends/);
  assert.match(statusLine(st('checking')), /Checking/);
  assert.equal(statusLine(st('none')), 'You have the newest version (0.1.0).');
  assert.match(statusLine(st('available', { release })), /0\.2\.0 is available\. You have 0\.1\.0/);
  assert.match(statusLine(st('downloading', { release, received: 2e6, total: 4e6 })), /2\.0 MB of 4\.0 MB/);
  assert.match(statusLine(st('ready', { release })), /chats and settings are kept/);
  assert.equal(statusLine(st('failed', { reason: 'Observatory could not reach GitHub.' })), 'Observatory could not reach GitHub.');
  assert.deepEqual(updateActions(st('idle')), ['check']);
  assert.deepEqual(updateActions(st('none')), ['check']);
  assert.deepEqual(updateActions(st('checking')), []);
  assert.deepEqual(updateActions(st('available', { release })), ['notes', 'download']);
  assert.deepEqual(updateActions(st('downloading', { release })), ['cancel']);
  assert.deepEqual(updateActions(st('ready', { release })), ['notes', 'install']);
  assert.deepEqual(updateActions(st('installing', { release })), []);
  assert.deepEqual(updateActions(st('failed', { release })), ['check', 'notes', 'download']);
  assert.deepEqual(updateActions(st('failed')), ['check']);
  assert.equal(checkedLine(st('none')), '');
  assert.match(checkedLine(st('none', { checkedAt: '2026-12-09T10:05:00Z' })), /^Last checked at \d\d:\d\d\.$/);
});

test('the top notice: a release to look at or install; nothing otherwise', () => {
  assert.equal(noticeFor(st('none')), null);
  assert.equal(noticeFor(st('idle')), null);
  assert.equal(noticeFor(null), null);
  assert.deepEqual(noticeFor(st('available', { release })), { text: 'Observatory 0.2.0 is available.', action: 'notes', label: 'What’s new…' });
  assert.equal(noticeFor(st('ready', { release })).action, 'notes');
  assert.match(noticeFor(st('failed', { release, reason: 'Bad signature.' })).text, /wasn’t updated\. Bad signature\./);
  assert.equal(noticeFor(st('downloading', { release })).action, null);
});

test('the one-time disclosure: only when checks are on, not yet told, and the setup isn’t telling it', () => {
  assert.equal(disclosureDue(null), false);
  assert.equal(disclosureDue({}), true, 'a new user: the default mode, not told');
  assert.equal(disclosureDue({}, { setupOpen: true }), false);
  assert.equal(disclosureDue({ updates: { mode: 'ask', disclosed: true } }), false);
  assert.equal(disclosureDue({ updates: { mode: 'off', disclosed: false } }), false);
  assert.equal(disclosureDue({ updates: { mode: 'download', disclosed: false } }), true);
});

test('the page uses only Observatory’s commands, never the updater plugin, and writes text only', () => {
  const files = ['js/updatesfmt.js', 'js/updates.js', 'js/settings/updatescard.js', 'js/settings/store.js', 'js/main.js'];
  for (const f of files) {
    const src = read(f);
    assert.doesNotMatch(src, /plugin:updater|@tauri-apps\/plugin-updater/, f);
    for (const bad of ['innerHTML', 'outerHTML', 'insertAdjacentHTML', 'document.write', 'eval(', 'new Function']) {
      assert.equal(src.includes(bad), false, `${f} uses ${bad}`);
    }
  }
  const store = read('js/settings/store.js');
  for (const c of ['updates_status', 'updates_check', 'updates_download', 'updates_cancel', 'updates_install',
    'ollama_install', 'ollama_install_cancel', 'local_ai_allow_unsigned']) {
    assert.match(store, new RegExp(`invoke\\('${c}'`), c);
  }
});

test('the version and notes are shown before anything is downloaded or installed', () => {
  const card = read('js/settings/updatescard.js');
  // Download and Restart open the notes dialog; they never call the core directly.
  assert.match(card, /download\.addEventListener\('click', \(\) => showReleaseNotes\(updates\)\)/);
  assert.match(card, /install\.addEventListener\('click', \(\) => showReleaseNotes\(updates\)\)/);
  assert.doesNotMatch(card, /updates\.(download|install)\(/);
  const page = read('js/updates.js');
  // Only the dialog's own button (beside the version and notes) downloads or installs.
  assert.equal(page.match(/updates\.(download|install)\(\)/g).length, 2);
  assert.match(page, /setText\(notes, notesText\(s\?\.release\?\.notes\)\)/);
  assert.match(page, /setText\(title, releaseTitle\(s\?\.release\)\)/);
  assert.match(page, /el\('pre', 'update-notes'/);
});

test('every update setting has its default and Reset; Allow an unsigned Ollama goes through the confirmation', () => {
  const card = read('js/settings/updatescard.js');
  assert.match(card, /resetLine\(label, modeLabel\(DEFAULT_UPDATE_MODE\), \(\) => save\(\{ updates: \{ mode: DEFAULT_UPDATE_MODE \} \}\)\)/);
  assert.match(card, /Check for updates now/);
  const ai = read('js/settings/localaicard.js');
  assert.match(ai, /allowUnsigned: false/);
  assert.match(ai, /settings\.api\.localAiAllowUnsigned\(on\)/);
  // Its Reset uses the same command (turning off needs no confirmation in the core).
  assert.match(ai, /resetLine\(label, def \? 'On' : 'Off', \(\) => set\(def\)\)/);
  assert.doesNotMatch(ai, /save\(\{ localAi: \{ allowUnsigned/);
  // The setup tells what a check sends next to the choice, and only then counts it as told.
  const wizard = read('js/setup/wizard.js');
  assert.match(wizard, /selectRow\('Updates', setupUpdateHelp\(\), UPDATE_MODES/);
  assert.match(wizard, /save\(\{ updates: \{ disclosed: true \} \}\)/);
  assert.match(read('index.html'), /id="update-notice"/);
});
