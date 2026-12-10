// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// S8a: the setup and the Local AI control. When the setup opens (first launch, existing user,
// `setup: "skip"`, resume), its steps, the system check's rows, which curated models fit a PC,
// the words for each Local AI state, the pasted-model conversion (hostile inputs included),
// the backup reminder, the hidden empty context meter, and the page rules for the new modules
// (one file holds every outside link, text nodes only, the bundle and mock know them).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';
import {
  STEPS, setupOf, setupMode, noticeText, visibleSteps, stepFrom, systemRows, pickTiers, modelFit,
  pullButtonText, diskProblem, pullProgressText, localAiView, localAiAnnouncement, backupDue, downloadSize,
  setupSaveAllowed, profileChoices, INSTALL_OLLAMA_LABEL, installProgressText, installOutcomeText,
} from '../js/setup/setupfmt.js';
import { pullNameFrom, checkPullName, quantFromFile, MAX_NAME_CHARS } from '../js/setup/modelref.js';
import { CATALOG } from '../js/setup/catalog.js';
import { LINKS, libraryPage } from '../js/setup/links.js';
import { TOUR_MARKS } from '../js/setup/tour.js';
import { createPulls } from '../js/setup/pulls.js';
import { meterShown } from '../js/chat/context.js';

const ui = fileURLToPath(new URL('..', import.meta.url));
const read = (p) => readFileSync(join(ui, p), 'utf8');
const GIB = 1024 ** 3;

// ---- when the setup opens ------------------------------------------------------------------

test('a first launch opens the setup; an existing user gets the notice; skip hides it for good', () => {
  // First launch: no settings file and no chats (the core's first_run), nothing saved yet.
  assert.equal(setupMode({ firstRun: true, settings: {} }), 'wizard');
  assert.equal(setupMode({ firstRun: true, settings: { setup: null } }), 'wizard');
  // An existing user who never saw the setup: the dismissible notice, never the dialog.
  assert.equal(setupMode({ firstRun: false, settings: {} }), 'notice');
  assert.equal(setupMode({ firstRun: false, settings: { setup: { noticeDismissed: true } } }), 'none');
  // Pre-seeded `setup: "skip"` hides it whatever else is true.
  assert.equal(setupMode({ firstRun: true, settings: { setup: 'skip' } }), 'none');
  assert.equal(setupMode({ firstRun: false, settings: { setup: 'skip' } }), 'none');
  // Finished or skipped from the dialog: nothing more.
  assert.equal(setupMode({ firstRun: false, settings: { setup: { state: 'done' } } }), 'none');
  assert.equal(setupMode({ firstRun: true, settings: { setup: { state: 'skipped' } } }), 'none');
});

test('progress is saved: open when the app closed resumes, closed part-way offers to continue', () => {
  const open = { setup: { state: 'active', step: 'model', path: 'custom' } };
  assert.equal(setupMode({ firstRun: false, settings: open }), 'resume');
  assert.deepEqual(setupOf(open), { state: 'active', step: 'model', path: 'custom', noticeDismissed: false });
  const paused = { setup: { state: 'paused', step: 'prefs' } };
  assert.equal(setupMode({ firstRun: false, settings: paused }), 'notice');
  assert.match(noticeText(paused), /isn’t finished/);
  assert.match(noticeText({}), /Quick setup available/);
  // Odd values fall back to safe defaults.
  assert.deepEqual(setupOf({ setup: { state: 'x', step: 'nowhere', path: 'p', noticeDismissed: 'yes' } }),
    { state: null, step: 'welcome', path: 'recommended', noticeDismissed: false });
  assert.equal(setupOf({ setup: 'skip' }), 'skip');
});

test('the Ollama step shows only when Ollama is missing or not running', () => {
  assert.deepEqual(STEPS, ['welcome', 'system', 'ollama', 'model', 'find', 'prefs', 'tour', 'done']);
  assert.ok(visibleSteps({ ollamaReady: false }).includes('ollama'));
  const ready = visibleSteps({ ollamaReady: true });
  assert.ok(!ready.includes('ollama'));
  assert.equal(stepFrom('system', 1, ready), 'model');
  assert.equal(stepFrom('model', -1, ready), 'system');
  assert.equal(stepFrom('welcome', -1, ready), 'welcome');
  assert.equal(stepFrom('done', 1, ready), 'done');
  // Saved on the Ollama step and Ollama now runs: the step stays reachable.
  assert.ok(visibleSteps({ ollamaReady: true, current: 'ollama' }).includes('ollama'));
});

test('a setup run by hand keeps setup: "skip" unless it is finished', () => {
  assert.equal(setupSaveAllowed(true, { state: 'active', step: 'system' }), false);
  assert.equal(setupSaveAllowed(true, { state: 'paused', step: 'model' }), false);
  assert.equal(setupSaveAllowed(true, { state: 'skipped', step: 'welcome' }), false);
  assert.equal(setupSaveAllowed(true, { state: 'done', step: 'done' }), true, 'finishing turns it back on');
  assert.equal(setupSaveAllowed(false, { state: 'active', step: 'system' }), true);
  const wizard = read('js/setup/wizard.js');
  assert.match(wizard, /if \(!setupSaveAllowed\(keepSkip, patch\)\) return/);
  assert.match(wizard, /keepSkip = s === 'skip';/);
});

test('the profile list always holds the current profile', () => {
  const ids = (path, mode) => profileChoices(path, mode).map(([id]) => id);
  assert.deepEqual(ids('recommended', 'chat'), ['chat']);
  assert.deepEqual(ids('recommended', 'developer'), ['chat', 'developer'], 'never a blank choice');
  assert.deepEqual(ids('custom', 'chat'), ['chat', 'developer']);
});

// ---- the system check -----------------------------------------------------------------------

const gpu = (gib, used = 0.6) => ({ state: 'running', name: 'NVIDIA GeForce RTX 4070', memory_total_bytes: gib * GIB, memory_used_bytes: used * GIB });
const check = (o = {}) => ({
  ollama: { installed: true, path: 'C:\\Users\\a\\AppData\\Local\\Programs\\Ollama\\ollama.exe', running: true, version: '0.12.3', owner: 'observatory', ...o },
  models: { folder: 'C:\\Users\\a\\.ollama\\models', source: 'default', drive: 'C:', freeBytes: 120e9 },
  otherApps: [],
});

test('the system check says each fact in plain words', () => {
  const rows = systemRows({ memory_total_bytes: 32 * GIB, gpu: gpu(12) }, check());
  const by = Object.fromEntries(rows.map((r) => [r.id, r]));
  assert.deepEqual(rows.map((r) => r.id), ['memory', 'gpu', 'disk', 'installed', 'running', 'others']);
  assert.equal(by.memory.value, '32 GB of memory (RAM)');
  assert.equal(by.gpu.value, 'NVIDIA GeForce RTX 4070, 12 GB of video memory');
  assert.equal(by.disk.value, '120.0 GB free on drive C: (Ollama’s models folder: C:\\Users\\a\\.ollama\\models)');
  // Which drive and why: OLLAMA_MODELS when it is set.
  const moved = systemRows({}, { ...check(), models: { folder: 'D:\\ai', source: 'ollama-models', drive: 'D:', freeBytes: 50e9 } });
  assert.equal(moved.find((r) => r.id === 'disk').value, '50.0 GB free on drive D: (Ollama’s models folder, set by OLLAMA_MODELS: D:\\ai)');
  assert.match(by.installed.value, /^Yes \(C:\\Users/);
  assert.equal(by.running.value, 'Yes, version 0.12.3');
  assert.equal(by.others.value, 'None found');
  assert.ok(rows.every((r) => r.state === 'ok'));
});

test('no NVIDIA card, Ollama missing, little room: each says so clearly', () => {
  const rows = systemRows(
    { memory_total_bytes: 6 * GIB, gpu: { state: 'unavailable', reason: 'nvidia-smi was not found' } },
    { ollama: { installed: false, running: false }, models: { folder: 'D:\\m', freeBytes: 4e9 }, otherApps: ['LM Studio', 'llama.cpp server'] },
  );
  const by = Object.fromEntries(rows.map((r) => [r.id, r]));
  assert.match(by.gpu.value, /^No NVIDIA graphics card found\. Models will run on the processor/);
  assert.equal(by.gpu.state, 'warn');
  assert.equal(by.memory.state, 'warn');
  assert.equal(by.disk.state, 'warn');
  assert.equal(by.installed.state, 'missing');
  assert.match(by.installed.value, /^No\. The next step/);
  assert.equal(by.running.value, 'No');
  assert.equal(by.others.value, 'LM Studio, llama.cpp server found. Observatory works with Ollama only for now.');
  // Still starting, outside instance, unknown disk.
  const early = systemRows({ gpu: { state: 'starting' } }, check({ owner: 'outside', version: null }));
  const e = Object.fromEntries(early.map((r) => [r.id, r]));
  assert.equal(e.gpu.value, 'Still looking…');
  assert.equal(e.memory.value, 'Not measured yet');
  assert.equal(e.running.value, 'Yes (started outside Observatory)');
  const nofree = systemRows({}, { ollama: {}, models: { folder: '\\\\nas\\m', freeBytes: null } });
  assert.equal(nofree.find((r) => r.id === 'disk').value, 'Can’t tell how much space is free for \\\\nas\\m');
});

// ---- picking models ------------------------------------------------------------------------

test('the curated list is well-formed: valid names, sizes, tiers, no cloud or MLX, no guessed licence', () => {
  assert.ok(CATALOG.length >= 9);
  const tags = new Set();
  for (const m of CATALOG) {
    assert.equal(checkPullName(m.tag).ok, true, m.tag);
    assert.ok(!tags.has(m.tag), `duplicate ${m.tag}`);
    tags.add(m.tag);
    assert.ok(['light', 'balanced', 'best'].includes(m.tier), m.tag);
    assert.ok(m.sizeBytes > 1e8 && m.sizeBytes < 50e9, m.tag);
    for (const k of ['name', 'goodFor', 'about', 'context']) assert.ok(typeof m[k] === 'string' && m[k].length > 2, `${m.tag} ${k}`);
    assert.ok(Array.isArray(m.features) && m.features.length, m.tag);
    assert.ok(m.minRamGb > 0, m.tag);
    assert.ok([false, 'light', 'balanced', 'alt'].includes(m.cpu), m.tag);
    assert.ok(!/cloud|mlx/i.test(m.tag), `never a cloud or MLX tag: ${m.tag}`);
    assert.ok(libraryPage(m.tag), `${m.tag} has a model page to link`);
  }
  // A licence only where the model's page states one (checked 2026-12-09: gpt-oss only).
  assert.deepEqual(CATALOG.filter((m) => m.licence).map((m) => m.tag), ['gpt-oss:20b']);
  for (const tier of ['light', 'balanced', 'best']) assert.ok(CATALOG.some((m) => m.tier === tier), tier);
  for (const role of ['light', 'balanced', 'alt']) assert.equal(CATALOG.filter((m) => m.cpu === role).length, 1, role);
});

test('three tiers follow the graphics card, Balanced in the middle and recommended', () => {
  const tagsOf = (p) => p.tiers.map((t) => `${t.id}=${t.model.tag}`);
  // A 10 GB card (with other models loaded now: judged on the whole card).
  const ten = pickTiers(CATALOG, { gpu: gpu(10, 7.2), ramBytes: 32 * GIB });
  assert.equal(ten.cpuOnly, false);
  assert.deepEqual(tagsOf(ten), ['light=qwen3.5:4b', 'balanced=qwen3.5:9b', 'best=gemma4:12b']);
  assert.equal(ten.recommended, 'qwen3.5:9b');
  for (const t of ten.tiers) assert.equal(t.fit.level, 'fits', t.model.tag);
  // "Fast and light" is clearly smaller than the recommended pick on every card.
  for (const g of [4, 8, 10, 16, 24]) {
    const p = pickTiers(CATALOG, { gpu: gpu(g), ramBytes: 64 * GIB });
    const light = p.tiers.find((t) => t.id === 'light');
    const bal = p.tiers.find((t) => t.id === 'balanced');
    if (light && bal) assert.ok(light.model.sizeBytes < bal.model.sizeBytes, `${g} GB: light ${light.model.tag} vs ${bal.model.tag}`);
  }
  const eight = pickTiers(CATALOG, { gpu: gpu(8), ramBytes: 16 * GIB });
  assert.deepEqual(tagsOf(eight), ['light=qwen3.5:2b', 'balanced=gemma4:e2b', 'best=qwen3.5:9b']);
  const sixteen = pickTiers(CATALOG, { gpu: gpu(16), ramBytes: 32 * GIB });
  assert.deepEqual(tagsOf(sixteen), ['light=gemma4:e2b', 'balanced=gemma4:12b', 'best=gpt-oss:20b']);
  const big = pickTiers(CATALOG, { gpu: gpu(24), ramBytes: 64 * GIB });
  assert.equal(big.tiers.at(-1).model.tag, 'gemma4:31b', 'the largest model fits a 24 GB card');
  // The computer's memory limits too: 16 GB of RAM keeps the 32 GB models out.
  assert.ok(pickTiers(CATALOG, { gpu: gpu(24), ramBytes: 16 * GIB }).tiers.every((t) => t.model.minRamGb <= 16));
  // A small card: still the smallest choices, the balanced one recommended.
  const four = pickTiers(CATALOG, { gpu: gpu(4), ramBytes: 16 * GIB });
  assert.deepEqual(tagsOf(four), ['light=qwen3.5:0.8b', 'balanced=llama3.2:3b', 'best=qwen3.5:2b']);
  assert.equal(four.recommended, 'llama3.2:3b');
  // No NVIDIA card: the three CPU picks, as the memory allows.
  const cpu16 = pickTiers(CATALOG, { gpu: { state: 'unavailable' }, ramBytes: 16 * GIB });
  assert.equal(cpu16.cpuOnly, true);
  assert.deepEqual(tagsOf(cpu16), ['light=qwen3.5:0.8b', 'balanced=qwen3.5:2b', 'alt=llama3.2:3b']);
  assert.equal(cpu16.recommended, 'qwen3.5:2b');
  const cpu4 = pickTiers(CATALOG, { gpu: null, ramBytes: 4 * GIB });
  assert.deepEqual(tagsOf(cpu4), ['light=qwen3.5:0.8b']);
  assert.equal(cpu4.recommended, 'qwen3.5:0.8b');
  assert.equal(modelFit(CATALOG[0], null), null);
});

test('the download button says who downloads how much from where', () => {
  const qwen = CATALOG.find((m) => m.tag === 'qwen3.5:9b');
  assert.equal(pullButtonText(qwen), 'Download: Ollama will download about 6.6 GB from ollama.com');
  assert.equal(downloadSize(815e6), '815 MB');
  assert.equal(diskProblem(qwen, 100e9), null);
  assert.equal(diskProblem(qwen, null), null, 'unknown: the core checks again');
  assert.match(diskProblem(qwen, 7e9), /^Not enough free space: Qwen 3\.5 9B needs about 6\.6 GB plus 1 GB to spare, and the drive has 7\.0 GB free\.$/);
});

test('the shared download: one at a time, progress for every listener, Cancel from anywhere', async () => {
  const sent = [];
  let finish = null;
  let cancelled = 0;
  const api = {
    modelsPull: (name, size, onEvent) => new Promise((resolve) => {
      sent.push([name, size]);
      onEvent({ status: 'pulling abc', completed: 1e9, total: 4e9 });
      finish = resolve;
    }),
    modelsPullCancel: async () => { cancelled += 1; finish?.({ outcome: 'cancelled', name: sent.at(-1)[0] }); return true; },
  };
  const events = [];
  globalThis.window ??= { dispatchEvent() {} };
  const pulls = createPulls(api);
  pulls.onChange((cur) => events.push(cur ? `${cur.name} ${cur.view.pct}` : 'none'));
  const ends = [];
  pulls.onEnd((r, err) => ends.push([r?.outcome ?? null, err ? String(err.message) : null]));
  const run = pulls.start('qwen3.5:9b', 6.6e9);
  assert.equal(pulls.current.name, 'qwen3.5:9b');
  assert.equal(pulls.current.view.pct, 25, 'a setup opened again sees how far it is');
  await assert.rejects(pulls.start('gemma4:12b', 7.7e9), /qwen3\.5:9b is still downloading/);
  await pulls.cancel();
  assert.deepEqual(await run, { outcome: 'cancelled', name: 'qwen3.5:9b' });
  assert.equal(pulls.current, null);
  assert.equal(cancelled, 1);
  assert.deepEqual(sent, [['qwen3.5:9b', 6.6e9]]);
  assert.deepEqual(events, ['qwen3.5:9b null', 'qwen3.5:9b 25', 'none']);
  assert.deepEqual(ends, [['cancelled', null]]);
});

test('download progress in plain words', () => {
  assert.deepEqual(pullProgressText({ status: 'pulling manifest' }), { text: 'Asking ollama.com what to download…', pct: null });
  assert.deepEqual(pullProgressText({ status: 'pulling abc', completed: 1.3e9, total: 5.2e9 }), { text: 'Downloading… 1.3 GB of 5.2 GB (25%)', pct: 25 });
  assert.equal(pullProgressText({ status: 'verifying sha256 digest' }).text, 'Checking the download…');
  assert.equal(pullProgressText({}).text, 'Starting…');
  assert.equal(pullProgressText({ completed: 9e9, total: 5e9 }).pct, 100);
});

// ---- Local AI --------------------------------------------------------------------------------

test('each Local AI state has its words and its action', () => {
  const v = (s) => localAiView(s);
  assert.deepEqual([v({ state: 'off' }).label, v({ state: 'off' }).action], ['Local AI: off', 'start']);
  assert.deepEqual([v({ state: 'on', owner: 'observatory' }).action, v({ state: 'on' }).actionLabel], ['stop', 'Turn off']);
  assert.match(v({ state: 'on', owner: 'outside' }).title, /started outside Observatory.*tray icon/);
  assert.equal(v({ state: 'starting' }).busy, true);
  assert.equal(v({ state: 'starting' }).action, null);
  assert.equal(v({ state: 'stopping' }).action, null);
  assert.deepEqual([v({ state: 'failed', reason: 'Port in use.' }).actionLabel, v({ state: 'failed', reason: 'Port in use.' }).title], ['Retry', 'Port in use.']);
  assert.equal(v({ state: 'not-installed' }).action, 'setup');
  assert.equal(v(null).label, 'Local AI: off');
});

test('state changes are announced once, with the reason when it failed', () => {
  assert.equal(localAiAnnouncement({ state: 'on' }, { state: 'starting' }), 'Local AI is on.');
  assert.equal(localAiAnnouncement({ state: 'on', owner: 'outside' }, null), 'Local AI is on (started outside Observatory).');
  assert.equal(localAiAnnouncement({ state: 'failed', reason: 'It stopped.' }, { state: 'starting' }), 'Local AI could not start. It stopped.');
  assert.equal(localAiAnnouncement({ state: 'on' }, { state: 'on' }), null);
  assert.equal(localAiAnnouncement({ state: 'on', note: 'Unloaded.' }, { state: 'on' }), 'Unloaded.');
  assert.equal(localAiAnnouncement({ state: 'off', note: 'Stopped.' }, { state: 'stopping' }), 'Stopped.');
});

// ---- pasted models ---------------------------------------------------------------------------

test('Hugging Face links and Ollama names become the name Ollama downloads', () => {
  const name = (s) => pullNameFrom(s).name;
  assert.equal(name('qwen3:8b'), 'qwen3:8b');
  assert.equal(name('  ollama pull llama3.2:3b '), 'llama3.2:3b');
  assert.equal(name('ollama run huihui_ai/qwen3-abliterated:8b'), 'huihui_ai/qwen3-abliterated:8b');
  assert.equal(name('https://ollama.com/library/gemma3:12b'), 'gemma3:12b');
  assert.equal(name('https://ollama.com/huihui_ai/qwen3-abliterated'), 'huihui_ai/qwen3-abliterated');
  assert.equal(name('https://huggingface.co/bartowski/Llama-3.2-3B-Instruct-GGUF'), 'hf.co/bartowski/Llama-3.2-3B-Instruct-GGUF');
  assert.equal(name('https://huggingface.co/bartowski/Llama-3.2-3B-Instruct-GGUF/tree/main?not-for-us=1#x'), 'hf.co/bartowski/Llama-3.2-3B-Instruct-GGUF');
  assert.equal(name('https://hf.co/unsloth/Qwen3-8B-GGUF/'), 'hf.co/unsloth/Qwen3-8B-GGUF');
  const file = pullNameFrom('https://huggingface.co/bartowski/Qwen_Qwen3-8B-GGUF/blob/main/Qwen_Qwen3-8B-Q5_K_M.gguf');
  assert.equal(file.name, 'hf.co/bartowski/Qwen_Qwen3-8B-GGUF:Q5_K_M');
  assert.match(file.note, /Q5_K_M, read from the file name/);
  assert.match(pullNameFrom('https://huggingface.co/u/r').note, /Ollama picks one/);
  assert.equal(name('hf.co/user/repo:IQ2_XXS'), 'hf.co/user/repo:IQ2_XXS');
  assert.equal(name('huggingface.co/mradermacher/Huihui-gemma-4-E4B-it-abliterated-GGUF:Q4_K_S'), 'hf.co/mradermacher/Huihui-gemma-4-E4B-it-abliterated-GGUF:Q4_K_S');
  assert.equal(quantFromFile('x-IQ4_XS.gguf'), 'IQ4_XS');
  assert.equal(quantFromFile('x.Q8_0.gguf'), 'Q8_0');
  assert.equal(quantFromFile('x-bf16.gguf'), 'BF16');
  assert.equal(quantFromFile('README.md'), null);
});

test('hostile and odd pastes are refused before anything is sent', () => {
  const long = `a${'b'.repeat(MAX_NAME_CHARS)}`;
  for (const bad of [
    '', '   ', 'javascript:alert(1)', 'file:///C:/Windows/System32/calc.exe', 'ftp://huggingface.co/a/b',
    'https://evil.example/a/b', 'https://huggingface.co.evil.example/a/b', 'https://user:pw@huggingface.co/a/b',
    'https://huggingface.co/a', 'https://ollama.com/a/b/c', 'https://huggingface.co/a/b/blob/main/README.md',
    'llama3 && calc', 'llama3; rm -rf /', 'llama3|whoami', '$(calc)', '`calc`', 'llama3 > out.txt', 'qwen3:8b\ncalc',
    '..\\..\\Windows', '../../etc/passwd', 'a/../b', 'hf.co/a/../b', 'hf.co/a/b/c', 'hf.co/a', 'hf.co//b',
    'C:\\Windows\\notepad.exe', '\\\\server\\share\\m', 'Qwen3:8b', 'qwen3:', ':8b', 'qwen3:8b:extra', 'qwen 3',
    'qwen3\u202e:8b', 'qwén3', 'qwen3\u0000', 'qwen3.', long, '"qwen3"', "'qwen3'", 'qwen3%20', 'qwen3?x=1', 'qwen3#x',
    'ollama pull qwen3 && calc', 'gpt-oss:120b-cloud', 'kimi-k2:cloud',
  ]) {
    const r = pullNameFrom(bad);
    assert.equal(r.ok, false, JSON.stringify(bad));
    assert.ok(typeof r.reason === 'string' && r.reason.length > 10, JSON.stringify(bad));
  }
  assert.match(pullNameFrom('gpt-oss:120b-cloud').reason, /Cloud models run on someone else’s computer/);
});

test('the page check matches the core’s list of accepted names (local_ai/names.rs)', () => {
  const rust = read('../src-tauri/src/local_ai/names.rs');
  const passing = [...rust.slice(rust.indexOf('fn library_and_hugging_face_names_pass'), rust.indexOf('fn hostile_and_odd_inputs_are_refused'))
    .matchAll(/\(\s*"([^"]+)",\s*"([^"]+)",?\s*\)/g)].map((m) => [m[1], m[2]]);
  assert.ok(passing.length >= 10, 'the Rust cases were found');
  for (const [input, want] of passing) assert.equal(checkPullName(input).name, want, input);
});

// ---- the backup reminder and the meter -------------------------------------------------------

test('the backup reminder is due after a week or a month, or at once with no backup', () => {
  const now = Date.parse('2026-12-09T12:00:00Z');
  const ago = (days) => new Date(now - days * 86400e3).toISOString();
  assert.equal(backupDue({ backupReminder: 'off', lastBackupAt: null }, now), false);
  assert.equal(backupDue({}, now), false);
  assert.equal(backupDue({ backupReminder: 'weekly', lastBackupAt: null }, now), true);
  assert.equal(backupDue({ backupReminder: 'weekly', lastBackupAt: ago(6) }, now), false);
  assert.equal(backupDue({ backupReminder: 'weekly', lastBackupAt: ago(7) }, now), true);
  assert.equal(backupDue({ backupReminder: 'monthly', lastBackupAt: ago(29) }, now), false);
  assert.equal(backupDue({ backupReminder: 'monthly', lastBackupAt: ago(31) }, now), true);
});

test('the context meter hides when there is nothing to measure', () => {
  const empty = { used: 0, limit: 8192, pct: 0, last: null };
  assert.equal(meterShown(true, null, empty), false, 'a new chat with only a known limit');
  assert.equal(meterShown(false, { pct: 3 }, empty), false, 'no chat');
  assert.equal(meterShown(true, { pct: 3 }, empty), true, 'an estimate for a draft');
  assert.equal(meterShown(true, null, { ...empty, used: 900, last: {} }), true, 'real counts');
  assert.match(read('js/chat/meter.js'), /const show = meterShown\(state\.current, u, real\)/);
});

// ---- page rules --------------------------------------------------------------------------------

const NEW_FILES = ['setup/links.js', 'setup/catalog.js', 'setup/modelref.js', 'setup/setupfmt.js', 'setup/pulls.js', 'setup/wizard.js', 'setup/tour.js',
  'setup/notices.js', 'localai.js', 'settings/localaicard.js',
  // S8b
  'updatesfmt.js', 'updates.js', 'settings/updatescard.js'];

test('every outside address is in links.js, and each opens only through the core', () => {
  for (const url of Object.values(LINKS)) assert.match(url, /^https:\/\/(ollama\.com|canirun\.ai|huggingface\.co)\//, url);
  assert.equal(libraryPage('qwen3:8b'), 'https://ollama.com/library/qwen3');
  assert.equal(libraryPage('hf.co/a/b'), null);
  const setupDir = join(ui, 'js', 'setup');
  const files = [...readdirSync(setupDir).map((f) => `setup/${f}`), 'localai.js', 'settings/localaicard.js', 'chat/models.js', 'main.js',
    'updatesfmt.js', 'updates.js', 'settings/updatescard.js'];
  for (const f of files) {
    if (f === 'setup/links.js') continue;
    assert.doesNotMatch(read(`js/${f}`), /https?:\/\//, `${f} has a web address outside links.js`);
  }
  const wizard = read('js/setup/wizard.js');
  assert.doesNotMatch(wizard, /window\.open|location\.href|<a /);
  assert.match(wizard, /api\.openExternal\(LINKS\.ollamaDownload\)/);
});

test('the new modules write text only and never relax a security rule', () => {
  for (const f of NEW_FILES) {
    const src = read(`js/${f}`);
    for (const bad of ['innerHTML', 'outerHTML', 'insertAdjacentHTML', 'document.write', 'eval(', 'new Function', 'setAttribute(\'style\'']) {
      assert.equal(src.includes(bad), false, `${f} uses ${bad}`);
    }
  }
  // Only the tour places itself (CSSOM writes, allowed by the CSP); nothing else writes styles.
  for (const f of NEW_FILES.filter((x) => x !== 'setup/tour.js')) assert.equal(read(`js/${f}`).includes('.style.'), false, f);
  // Raising the default profile goes through the permission engine (native confirmation).
  assert.match(read('js/setup/wizard.js'), /permissionSetProfile\(null, v === 'developer' \? 'coding' : 'chatOnly', 'default'\)/);
  assert.doesNotMatch(read('js/setup/wizard.js'), /save\(\{\s*mode:/);
});

test('the tour has four marks, each with a page, a target and words', () => {
  assert.equal(TOUR_MARKS.length, 4);
  for (const m of TOUR_MARKS) {
    assert.equal(m.page, 'chat');
    assert.ok(m.target && m.fallback && m.title && m.text.length > 20);
  }
  assert.match(read('js/setup/tour.js'), /announce\(/);
  assert.match(read('index.html'), /id="status-chip"/);
});

test('S8b: "Install Ollama for me" shows only when the core offers it, says what and where, and keeps the manual way', () => {
  const wizard = read('js/setup/wizard.js');
  // Never a disabled or placeholder button: the row is hidden unless the core can install
  // (or an installation is running), and never once Ollama is installed or running.
  assert.match(wizard, /setHidden\(installBox, Boolean\(o\.installed\) \|\| ollamaReady\(\) \|\| !\(check\?\.canInstallOllama === true \|\| running\)\)/);
  assert.doesNotMatch(wizard, /go\.disabled/);
  // The label says what is downloaded, from where, the signature check, and what happens next.
  assert.match(INSTALL_OLLAMA_LABEL, /OllamaSetup\.exe/);
  assert.match(INSTALL_OLLAMA_LABEL, /ollama\.com/);
  assert.match(INSTALL_OLLAMA_LABEL, /signed by Ollama Inc\./);
  assert.match(INSTALL_OLLAMA_LABEL, /installer/);
  // Only through the core's command; Cancel only while downloading; the manual link stays.
  assert.match(wizard, /api\.ollamaInstall\(/);
  assert.match(wizard, /setHidden\(cancel, !running \|\| install\.phase === 'installing' \|\| install\.phase === 'checking'\)/);
  assert.match(wizard, /api\.openExternal\(LINKS\.ollamaDownload\)/);
  assert.doesNotMatch(wizard, /One-click/i);
});

test('S8b: the install progress and outcome in plain words', () => {
  assert.match(installProgressText(null).text, /Asking ollama\.com/);
  const half = installProgressText({ phase: 'downloading', received: 5e8, total: 1e9 });
  assert.equal(half.pct, 50);
  assert.match(half.text, /500 MB of 1\.0 GB \(50%\)/);
  assert.equal(installProgressText({ phase: 'downloading', received: 3e6, total: null }).pct, null);
  assert.match(installProgressText({ phase: 'checking' }).text, /signature/);
  assert.match(installProgressText({ phase: 'installing' }).text, /its own window/);
  assert.equal(installOutcomeText({ outcome: 'installed' }).ok, true);
  assert.match(installOutcomeText({ outcome: 'cancelled' }).text, /deleted/);
  assert.match(installOutcomeText({ outcome: 'not-installed', exitCode: 2 }).text, /code 2/);
  assert.doesNotMatch(installOutcomeText({ outcome: 'not-installed', exitCode: null }).text, /code/);
  assert.match(installOutcomeText({}).text, /Check again/);
});

test('the preview bundle and mock know the S8a modules and commands', () => {
  const bundle = readFileSync(fileURLToPath(new URL('../../preview/bundle.py', import.meta.url)), 'utf8');
  const start = bundle.indexOf('ORDER = [');
  const order = bundle.slice(start, bundle.indexOf(']', start));
  const at = (m) => order.indexOf(`'js/${m}'`);
  for (const f of NEW_FILES) assert.ok(at(f) > 0, f);
  assert.ok(at('chat/fit.js') < at('setup/setupfmt.js'));
  assert.ok(at('setup/setupfmt.js') < at('localai.js') && at('setup/wizard.js') < at('setup/notices.js'));
  assert.ok(at('settings/localaicard.js') < at('pages/settings.js') && at('setup/wizard.js') < at('main.js'));
  const mock = readFileSync(fileURLToPath(new URL('../../preview/mock.js', import.meta.url)), 'utf8');
  assert.ok(at('updatesfmt.js') < at('updates.js') && at('updates.js') < at('settings/updatescard.js'));
  assert.ok(at('updatesfmt.js') < at('setup/wizard.js') && at('settings/updatescard.js') < at('pages/settings.js'));
  for (const c of ['local_ai_status', 'local_ai_start', 'local_ai_stop', 'setup_check', 'models_pull', 'models_pull_cancel',
    'ollama_install', 'ollama_install_cancel', 'local_ai_allow_unsigned', 'updates_status', 'updates_check', 'updates_download',
    'updates_cancel', 'updates_install']) {
    assert.match(mock, new RegExp(`case '${c}'`), c);
  }
});
