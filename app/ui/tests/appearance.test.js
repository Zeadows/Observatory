// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// S12b: Settings › Appearance, "Edit appearance" and profiles (the pure parts), and the rules
// the page code keeps (no innerHTML, custom CSS only through a constructed stylesheet).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  parseColour, toHex, contrastRatio, derivedTokens, readability, sizeValue, sameTokens, cssSize,
  valueWords, changeLines, profileFromSettings, baseTheme, freeName, MAX_CSS_BYTES,
} from '../js/settings/appearancefmt.js';
import { createHistory, placePanel, nextIndex, MAX_HISTORY } from '../js/editmodefmt.js';
import { hiddenChips, stripChoice, interfaceOf } from '../js/settings/interfacefmt.js';
import { TOKEN_SPECS, MAIN_COLOURS, editableTokens, AREAS } from '../js/appearance.js';
import { startFolded } from '../js/sidebar.js';
import { THEMES } from '../js/settings/prefs.js';

const read = (p) => readFileSync(new URL(`../${p}`, import.meta.url), 'utf8');

test('colours: only #rgb, #rrggbb and rgb() are read (as the Rust core)', () => {
  assert.deepEqual(parseColour('#abc'), [0xaa, 0xbb, 0xcc]);
  assert.deepEqual(parseColour(' #0A0B0C '), [10, 11, 12]);
  assert.deepEqual(parseColour('rgb(1, 2, 3)'), [1, 2, 3]);
  for (const bad of ['red', 'url(x)', 'var(--bg)', '#abcd', '#12345g', 'rgb(256, 0, 0)', 'expression(1)', '', null, '#'.padEnd(60, 'a')]) {
    assert.equal(parseColour(bad), null, String(bad));
  }
  assert.equal(toHex([255, 0, 16]), '#ff0010');
});

test('contrast maths matches WCAG (21:1 black on white, 1:1 same colour)', () => {
  assert.equal(Math.round(contrastRatio([0, 0, 0], [255, 255, 255]) * 10) / 10, 21);
  assert.equal(contrastRatio([40, 40, 40], [40, 40, 40]), 1);
  assert.ok(Math.abs(contrastRatio([0x76, 0x76, 0x76], [255, 255, 255]) - 4.54) < 0.01);
});

test('derived tokens follow the main colours, never overriding what the theme sets', () => {
  const base = (t) => ({ '--text': '#ffffff' })[t] ?? null;
  const d = derivedTokens({ '--bg': '#202020', '--surface': '#303030', '--accent': '#ffcc00', '--border': '#404040' }, base);
  assert.ok(d['--bg-rail'] && d['--surface-2'] && d['--surface-3'] && d['--border-strong']);
  assert.equal(d['--focus-ring'], '#ffcc00');
  assert.equal(d['--on-accent'], '#000000', 'dark text on a yellow accent');
  assert.equal(derivedTokens({ '--accent': '#1030a0' }, base)['--on-accent'], '#ffffff');
  const own = derivedTokens({ '--surface': '#303030', '--surface-2': '#111111', '--accent': '#ffcc00', '--on-accent': '#222222' }, base);
  assert.equal(own['--surface-2'], undefined);
  assert.equal(own['--on-accent'], undefined);
});

test('readability warns below AA and only for the pairs asked about', () => {
  const colours = { '--text': '#777777', '--bg': '#888888', '--accent': '#000000' };
  const warn = readability((t) => colours[t] ?? null);
  assert.ok(warn.some((w) => w.fg === '--text' && w.bg === '--bg'));
  assert.match(warn[0].text, /hard to read \(\d\.\d:1; at least 4\.5:1 is needed\)\./);
  assert.deepEqual(readability((t) => colours[t] ?? null, { only: ['--accent'] }).map((w) => w.fg), []);
  assert.deepEqual(readability((t) => ({ '--text': '#000000', '--bg': '#ffffff' })[t] ?? null), []);
});

test('sizes are clamped to their bounds; the CSS size counter caps at 64 KB', () => {
  const px = Object.entries(TOKEN_SPECS).find(([, s]) => s.kind === 'px');
  const [token, spec] = px;
  assert.equal(sizeValue(token, spec.max + 1000), `${spec.max}px`);
  assert.equal(sizeValue(token, -1000), `${spec.min}px`);
  assert.equal(sizeValue(token, 'abc'), null);
  assert.equal(sizeValue('--accent', 3), null, 'a colour token takes no size');
  assert.equal(cssSize('a'.repeat(MAX_CSS_BYTES)).over, false);
  assert.equal(cssSize('a'.repeat(MAX_CSS_BYTES + 1)).over, true);
  assert.ok(sameTokens({ a: '1' }, { a: '1' }) && !sameTokens({ a: '1' }, { a: '2' }) && !sameTokens({}, { a: '1' }));
});

test('every area offers tokens that exist, and the main colours are editable', () => {
  for (const c of MAIN_COLOURS) assert.equal(TOKEN_SPECS[c]?.kind, 'colour', c);
  for (const area of AREAS) for (const t of editableTokens(area)) assert.ok(TOKEN_SPECS[t], `${area}: ${t}`);
});

test('profile diffs read in plain words', () => {
  assert.equal(valueWords('theme', 'high-contrast'), THEMES.find(([k]) => k === 'high-contrast')[1]);
  assert.equal(valueWords('chipContext', false), 'Hidden');
  assert.equal(valueWords('monitorStrip', true), 'On');
  assert.equal(valueWords('tokens', {}), 'None');
  assert.equal(valueWords('tokens', { a: 1, b: 2 }), '2 custom colours and sizes');
  assert.deepEqual(changeLines([{ key: 'theme', label: 'Theme', from: 'system', to: 'dark' }]), ['Theme: System → Dark']);
  assert.deepEqual(changeLines(null), []);
});

test('a profile saved from the settings never holds permissions or the model', () => {
  const p = profileFromSettings({ theme: 'warm', showReasoning: true, mode: 'developer', allowedFolders: ['C:\\x'], model: 'm',
    systemPrompt: 'x', localAi: {}, interface: { density: 'compact' }, appearance: { tokens: { '--accent': '#fff' }, customCss: 'x' } });
  assert.deepEqual(Object.keys(p).sort(), ['appearance', 'interface', 'showReasoning', 'theme']);
  assert.deepEqual(p.appearance, { tokens: { '--accent': '#fff' } });
});

test('names and base themes', () => {
  assert.equal(baseTheme('system', true), 'dark');
  assert.equal(baseTheme('system', false), 'light');
  assert.equal(baseTheme('warm', true), 'warm');
  assert.equal(freeName('My theme', ['my theme', 'My theme 2']), 'My theme 3');
  assert.equal(freeName('  ', []), 'My theme');
});

test('edit mode: undo and redo in steps, no empty steps, capped history', () => {
  const h = createHistory({ a: '1' });
  assert.equal(h.set({ a: '1' }), false, 'no change, no step');
  h.set({ a: '2' });
  h.set({ a: '3' });
  assert.ok(h.changed() && h.canUndo() && !h.canRedo());
  h.undo();
  assert.deepEqual(h.now(), { a: '2' });
  h.redo();
  assert.deepEqual(h.now(), { a: '3' });
  h.undo(); h.undo();
  assert.equal(h.changed(), false);
  assert.equal(h.undo(), false);
  h.set({ b: '1' });
  assert.equal(h.canRedo(), false, 'a new edit drops the redo steps');
  for (let i = 0; i < MAX_HISTORY + 20; i++) h.set({ n: String(i) });
  let steps = 0;
  while (h.undo()) steps++;
  assert.equal(steps, MAX_HISTORY);
});

test('edit mode: the panel sits beside the area and stays inside the window', () => {
  const r = { left: 100, top: 100, right: 300, bottom: 200 };
  assert.deepEqual(placePanel(r, 200, 100, 1000, 800), { left: 312, top: 100 });
  assert.deepEqual(placePanel({ left: 700, top: 100, right: 990, bottom: 200 }, 200, 100, 1000, 800), { left: 488, top: 100 });
  const big = placePanel({ left: 0, top: 0, right: 1000, bottom: 800 }, 300, 300, 1000, 800);
  assert.ok(big.left >= 12 && big.top >= 12 && big.left + 300 <= 988 && big.top + 300 <= 788);
  assert.deepEqual(placePanel(r, 200, 900, 1000, 800).top, 12, 'a tall panel is clamped to the top');
});

test('edit mode: arrow keys move between areas, wrapping', () => {
  assert.equal(nextIndex('ArrowRight', 2, 3), 0);
  assert.equal(nextIndex('ArrowLeft', 0, 3), 2);
  assert.equal(nextIndex('Home', 2, 3), 0);
  assert.equal(nextIndex('End', 0, 3), 2);
  assert.equal(nextIndex('Enter', 0, 3), null);
});

test('layout settings: hidden chips, the strip choice and the sidebar at start-up', () => {
  assert.equal(hiddenChips(interfaceOf({})), '');
  assert.equal(hiddenChips(interfaceOf({ interface: { chipContext: false, chipModel: false } })), 'context model');
  assert.equal(stripChoice({ monitorStrip: false, stripPlace: 'bottom' }), 'off');
  assert.equal(stripChoice({ monitorStrip: true, stripPlace: 'bottom' }), 'bottom');
  assert.equal(stripChoice({ monitorStrip: true }), 'top');
  assert.equal(startFolded('open', true), false);
  assert.equal(startFolded('folded', false), true);
  assert.equal(startFolded('remember', true), true);
  assert.equal(interfaceOf({ interface: { fontFamily: 'comic', sidebarSide: 'up' } }).fontFamily, 'default');
  assert.equal(interfaceOf({ interface: { sidebarSide: 'up' } }).sidebarSide, 'left');
});

test('S12b page code: no innerHTML, and custom CSS only through a constructed stylesheet', () => {
  for (const f of ['js/settings/appearanceapply.js', 'js/settings/appearancetab.js', 'js/settings/profilestab.js', 'js/editmode.js']) {
    const code = read(f);
    assert.doesNotMatch(code, /innerHTML|outerHTML|insertAdjacentHTML|document\.write/, f);
  }
  const apply = read('js/settings/appearanceapply.js');
  assert.match(apply, /new CSSStyleSheet\(\)/);
  assert.match(apply, /replaceSync\(/);
  assert.match(apply, /adoptedStyleSheets/);
  assert.doesNotMatch(apply, /createElement\('style'\)|el\('style'/, 'a <style> element is blocked by the CSP');
  assert.match(apply, /style\.setProperty\(/, 'tokens go through the CSSOM, which the CSP allows');
});
