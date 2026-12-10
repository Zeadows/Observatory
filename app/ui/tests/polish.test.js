// The final-review polish: one size formatter, the Chat page's Ollama status, the palette with
// chats, icons and keys, refused-file and refused-lookup wording, Developer starter questions,
// the chart's resting scale and the folder of a file. Run: node --test "app/ui/tests/*.test.js"
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { bytesText, DASH } from '../js/format.js';
import { ollamaStatus, modelLabel, modelTitle } from '../js/chat/chatfmt.js';
import { paletteItems, PALETTE_MAX_CHATS, PALETTE_ICONS, ROADMAP } from '../js/areas.js';
import { errorShort } from '../js/chat/attachfmt.js';
import { lookupChipText, lookupChipDetail, refusedChipText, devSuggestions } from '../js/chat/toolfmt.js';
import { guideLabels, yDomain } from '../js/chartmath.js';
import { parentFolder } from '../js/settings/datafmt.js';

const KIB = 1024;
const MIB = 1024 ** 2;
const GIB = 1024 ** 3;

test('one size formatter: binary units, whole KiB, one decimal from MiB up', () => {
  assert.equal(bytesText(0), '0 bytes');
  assert.equal(bytesText(1), '1 byte');
  assert.equal(bytesText(512), '512 bytes');
  assert.equal(bytesText(1023), '1023 bytes');
  assert.equal(bytesText(KIB), '1 KiB');
  assert.equal(bytesText(14 * KIB + 100), '14 KiB');
  assert.equal(bytesText(2.5 * MIB), '2.5 MiB');
  assert.equal(bytesText(41.2e6), '39.3 MiB');
  assert.equal(bytesText(5.2e9), '4.8 GiB', 'Ollama’s decimal sizes read in GiB like the Monitor');
  assert.equal(bytesText(10 * GIB), '10.0 GiB');
  assert.equal(bytesText(150 * GIB), '150 GiB');
  assert.equal(bytesText(3 * 1024 * GIB), '3.0 TiB');
});

test('the size formatter never shows "1024 KiB" and never a zero for missing data', () => {
  assert.equal(bytesText(MIB - 1), '1.0 MiB');
  assert.equal(bytesText(GIB - 1), '1.0 GiB');
  assert.equal(bytesText(1023.6 * KIB), '1.0 MiB');
  assert.equal(bytesText(null), DASH);
  assert.equal(bytesText(undefined), DASH);
  assert.equal(bytesText(Number.NaN), DASH);
  assert.equal(bytesText(-5), DASH);
  assert.equal(bytesText(null, 'unknown'), 'unknown');
});

test('every page formats sizes the same way (no decimal GB or MB left)', () => {
  const dir = fileURLToPath(new URL('../js/', import.meta.url));
  const files = ['chat/chatfmt.js', 'chat/attachfmt.js', 'chat/toolfmt.js', 'settings/prefs.js', 'settings/datafmt.js',
    'settings/usage.js', 'settings/data.js'];
  for (const f of files) {
    const src = readFileSync(`${dir}${f}`, 'utf8');
    assert.doesNotMatch(src, /\/\s*1e[369]\b/, `${f} divides by a decimal unit`);
    assert.doesNotMatch(src, /`[^`]*\$\{[^}]*\}\s*(KB|MB|GB)`/, `${f} builds a decimal unit label`);
  }
});

test('Chat status: Ollama’s state from chat_models, never a telemetry dot', () => {
  assert.deepEqual(
    { ...ollamaStatus({ reachable: null }), title: undefined },
    { state: 'none', text: 'Checking Ollama…', title: undefined },
  );
  const down = ollamaStatus({ reachable: false, models: [], error: 'Connection refused at http://127.0.0.1:11434.' });
  assert.equal(down.state, 'down');
  assert.equal(down.text, 'Ollama not running');
  assert.match(down.title, /Connection refused at http:\/\/127\.0\.0\.1:11434\.$/);
  assert.doesNotMatch(down.title, /\.\./);
  const none = ollamaStatus({ reachable: true, version: '0.12.3', models: [] });
  assert.deepEqual([none.state, none.text], ['warn', 'Ollama · no models']);
  const one = ollamaStatus({ reachable: true, models: [{ name: 'a' }] });
  assert.equal(one.text, 'Ollama · 1 model');
  const three = ollamaStatus({ reachable: true, version: '0.12.3', models: [{}, {}, {}] }, { checkedAt: Date.UTC(2026, 11, 9, 14, 2) });
  assert.deepEqual([three.state, three.text], ['ok', 'Ollama · 3 models']);
  assert.match(three.title, /^Ollama 0\.12\.3 is running with 3 models installed\. Checked at \d\d:\d\d\.$/);
  for (const s of [down, none, one, three]) assert.doesNotMatch(s.text, /Updated|ago/);
});

test('a narrow chat header lists model names only; the tooltip keeps the rest', () => {
  const m = { name: 'qwen3:8b', family: 'qwen3', parameter_size: '8.2B', quantization: 'Q4_K_M', size_bytes: 5.2e9 };
  assert.equal(modelLabel(m), 'qwen3:8b  ·  8.2B · Q4_K_M');
  assert.equal(modelLabel(m, { compact: true }), 'qwen3:8b');
  assert.equal(modelTitle(m), 'qwen3:8b\nFamily: qwen3\nParameters: 8.2B · Q4_K_M\nSize: 4.8 GiB');
});

const chat = (id, title) => ({ id, title, open: () => id });

test('palette: chats are found by title, behind pages and commands that match as well', () => {
  const actions = [{ id: 'chat:new', label: 'Chat: new chat', hint: 'Start a new conversation', keys: 'Ctrl+Shift+O', route: 'chat' }];
  const chats = [chat('a', 'Rust ownership, explained simply'), chat('b', 'Weekend project ideas'), chat('c', 'Rust lifetimes')];
  assert.equal(paletteItems('', actions, chats).some((i) => i.kind === 'chat'), false, 'no chats before anything is typed');
  const rust = paletteItems('rust', actions, chats);
  assert.deepEqual(rust.filter((i) => i.kind === 'chat').map((i) => i.id), ['chat:open:a', 'chat:open:c']);
  const hit = rust.find((i) => i.id === 'chat:open:a');
  assert.equal(hit.route, 'chat');
  assert.equal(hit.run(), 'a', 'running a chat entry opens that chat');
  assert.deepEqual(hit.icon, PALETTE_ICONS.chat);
  assert.equal(paletteItems('chat', actions, [chat('x', 'Chat about cats')])[0].id, 'go:chat', 'the page wins a tie with a chat');
  assert.equal(paletteItems('weekend', actions, chats)[0].id, 'chat:open:b');
  const many = Array.from({ length: 20 }, (_, i) => chat(`m${i}`, `Notes ${i}`));
  assert.equal(paletteItems('notes', [], many).filter((i) => i.kind === 'chat').length, PALETTE_MAX_CHATS);
  assert.equal(paletteItems('qqqq', actions, chats).length, 0);
});

test('palette: every result has an icon; shortcuts travel as keys, not inside hints', () => {
  const actions = [
    { id: 'chat:new', label: 'Chat: new chat', hint: 'Start a new conversation', keys: 'Ctrl+Shift+O', route: 'chat' },
    { id: 'theme:dark', label: 'Theme: dark', hint: 'Use the dark theme' },
    { id: 'app:log-folder', label: 'Open log folder', hint: 'Show the log files', icon: ['M1 1'] },
    { id: 'x', label: 'Something', hint: 'Else' },
  ];
  const all = paletteItems('', actions);
  for (const i of all) assert.ok(Array.isArray(i.icon) && i.icon.length, `${i.id} has an icon`);
  const byId = Object.fromEntries(all.map((i) => [i.id, i]));
  assert.equal(byId['chat:new'].keys, 'Ctrl+Shift+O');
  assert.doesNotMatch(byId['chat:new'].hint, /Ctrl/);
  assert.deepEqual(byId['theme:dark'].icon, PALETTE_ICONS.theme);
  assert.deepEqual(byId['app:log-folder'].icon, ['M1 1'], 'an action’s own icon wins');
  assert.deepEqual(byId.x.icon, PALETTE_ICONS.command);
  assert.deepEqual(byId['go:roadmap'].icon, ROADMAP.icon);
});

test('a refused file is one short line; the full reason stays for the tooltip', () => {
  const zip = "This kind of file can't be read here. PDFs, images, and text or code files work.";
  assert.equal(errorShort('holiday photos.zip', zip), 'Can’t read .zip files');
  assert.equal(errorShort('noext', zip), 'Can’t read this kind of file');
  assert.equal(errorShort('a.bin', 'Too big (25.0 MiB; the limit is 20 MiB).'), 'Too big to attach');
  assert.equal(errorShort('s.pdf', 'This PDF has no text to read. It is probably scanned pages (pictures of text).'), 'No text (scanned pages?)');
  assert.equal(errorShort('e.txt', 'That file is empty.'), 'No text in it');
  assert.equal(errorShort('p.pdf', 'This PDF is password-protected, so it can’t be read.'), 'Password-protected');
  assert.equal(errorShort('x', 'Something new went wrong.'), 'Something new went wrong.', 'unknown wording is kept');
});

test('a refused lookup chip is short; the reason is in its detail', () => {
  const env = { tool: 'read_file', args: { path: '.env' }, ok: false, status: 'done',
    summary: 'Refused: .env looks like a private file (keys or passwords), so it is never read.' };
  assert.equal(lookupChipText(env), 'Refused .env (private file)');
  assert.equal(refusedChipText(env), 'Refused .env (private file)');
  assert.match(lookupChipDetail(env), /^Refused: \.env looks like a private file/);
  const outside = { tool: 'list_folder', args: { path: 'C:\\Windows\\System32' }, ok: false, status: 'done',
    summary: 'Refused: C:\\Windows\\System32 is outside the allowed folders.' };
  assert.equal(lookupChipText(outside), 'Refused System32 (outside your folders)');
  const odd = { tool: 'search_text', args: {}, ok: false, status: 'done', summary: 'Give some text to search for.' };
  assert.equal(lookupChipText(odd), 'Refused search text');
  const long = { tool: 'read_file', args: { path: `${'a'.repeat(60)}.txt` }, ok: false, status: 'done', summary: 'too big' };
  assert.ok(lookupChipText(long).length < 60);
  const done = { tool: 'read_file', args: { path: 'a.rs' }, ok: true, status: 'done', summary: 'a.rs (3 lines)' };
  assert.equal(lookupChipText(done), 'a.rs (3 lines)');
  assert.equal(lookupChipDetail(done), 'See exactly what the model read');
});

test('Developer mode starter questions name the allowed folders', () => {
  assert.deepEqual(devSuggestions([]), []);
  assert.deepEqual(devSuggestions(undefined), []);
  assert.deepEqual(devSuggestions(['C:\\Users\\alex\\projects\\observatory', 'D:\\notes\\recipes']), [
    'Summarise the README in observatory',
    'Where is the main entry point in observatory?',
    'What is in recipes?',
  ]);
  assert.equal(devSuggestions(['C:\\code\\app\\']).at(-1), 'Find the TODO comments in app');
});

test('the chart labels both ends of its scale at rest, and the fitted range in Fit', () => {
  const fixed = guideLabels(yDomain([], { fit: false }));
  assert.deepEqual(fixed.filter((l) => l.edge).map((l) => l.text), ['0%', '100%']);
  assert.deepEqual(fixed.filter((l) => !l.edge).map((l) => l.text), ['50%']);
  const entries = [{ min: 40, max: 44, mean: 42 }, { min: 41, max: 47, mean: 44 }];
  const fit = yDomain(entries, { fit: true });
  const labels = guideLabels(fit);
  assert.equal(labels[0].edge, true);
  assert.equal(labels.at(-1).edge, true);
  assert.equal(labels[0].value, fit.lo);
  assert.equal(labels.at(-1).value, fit.hi);
});

test('Open folder next to a file opens the folder holding it', () => {
  assert.equal(parentFolder('C:\\Users\\you\\AppData\\Roaming\\com.zead.observatory\\settings.json'),
    'C:\\Users\\you\\AppData\\Roaming\\com.zead.observatory');
  assert.equal(parentFolder('C:\\settings.json'), 'C:\\');
  assert.equal(parentFolder('/home/x/settings.json'), '/home/x');
  assert.equal(parentFolder('C:\\data\\logs\\'), 'C:\\data');
  assert.equal(parentFolder('settings.json'), null);
  assert.equal(parentFolder(''), null);
});

test('the new modules never build HTML from text', () => {
  const dir = fileURLToPath(new URL('../js/', import.meta.url));
  for (const f of ['settings/paths.js', 'shell.js', 'areas.js']) {
    const src = readFileSync(`${dir}${f}`, 'utf8');
    for (const bad of ['innerHTML', 'outerHTML', 'insertAdjacentHTML', 'document.write', 'createContextualFragment', "setAttribute('style'"]) {
      assert.equal(src.includes(bad), false, `${f} uses ${bad}`);
    }
  }
});
