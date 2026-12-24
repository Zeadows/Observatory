// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// S7b regression run: every keyboard shortcut the app lists (Settings › Interface and the
// shortcuts dialog) has a key handler in the page code. This is a STATIC wiring check: it reads
// the source and fails when a listed shortcut loses its handler (or a new one is listed without
// one). It does not press the keys; what each key does is checked by hand (12-final-report.md,
// manual checklist).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { shortcutList } from '../js/settings/interfacefmt.js';

const src = (file) => readFileSync(new URL(`../js/${file}`, import.meta.url), 'utf8');

// Listed key text → where its handler lives and what the handler must test for.
const HANDLERS = {
  F10: [['appmenu.js', /key === 'F10'[^\n]*\{/]],
  'Ctrl+,': [['appmenu.js', /event\.ctrlKey[\s\S]{0,100}key === ','\) preferences\(\)/]],
  'Ctrl+= / Ctrl+- / Ctrl+0': [
    ['appmenu.js', /key === '='/], ['appmenu.js', /key === '-'/], ['appmenu.js', /key === '0'/],
  ],
  'Ctrl+K': [['shell.js', /ctrlKey[^\n]*key\.toLowerCase\(\) === 'k'/]],
  'Ctrl+Shift+O': [['pages/chat.js', /ctrlKey && e\.shiftKey[^\n]*key\.toLowerCase\(\) === 'o'/]],
  'Ctrl+Shift+F': [['pages/chat.js', /key\.toLowerCase\(\) !== 'f'[\s\S]{0,120}if \(e\.shiftKey\)[\s\S]{0,60}searchAll\(\)/]],
  'Ctrl+F': [['pages/chat.js', /key\.toLowerCase\(\) !== 'f'[\s\S]{0,200}ctx\.find\.open\(\)/]],
  // S12a: Ctrl+B folds the whole sidebar (it was the chat list's).
  'Ctrl+B': [['sidebar.js', /ctrlKey && !e\.shiftKey[^\n]*key\.toLowerCase\(\) === 'b'/]],
  'Ctrl+Shift+S': [['pages/chat.js', /ctrlKey && e\.shiftKey[^\n]*key\.toLowerCase\(\) === 's'/]],
  '↑': [['chat/composer.js', /key === 'ArrowUp'[^\n]*!inputEl\.value[^\n]*editLast\(\)/]],
  'Enter / Shift+Enter': [['chat/find.js', /key === 'Enter'/]],
  'Ctrl+F / /': [['settings/search.js', /key\.toLowerCase\(\) === 'f'/], ['settings/search.js', /key === '\/'/]],
  // "Esc" appears in several groups: stop a reply, close the find bar, clear the Settings search,
  // hide the quick ask box.
  // Dialogs and the palette are <dialog> elements, which the browser closes on Esc itself.
  // S18a: the quick ask box (its keys are tested in quickask.test.js).
  'Ctrl+N': [['quickaskfmt.js', /ctrlKey[^\n]*toLowerCase\(\) === 'n'/]],
  Esc: [
    ['quickaskfmt.js', /key === 'Escape'/],
    ['pages/chat.js', /key === 'Escape' && state\.active && ctx\.replyRunning\(\)/],
    ['chat/find.js', /key === 'Escape'/],
    ['settings/search.js', /key === 'Escape'/],
  ],
  // The send keys depend on the setting; isSendKey is tested in features.test.js.
  Enter: [['chat/composer.js', /if \(isSendKey\(e, sendKeyNow\(\)\)\)/], ['settings/search.js', /key === 'Enter'/]],
  'Ctrl+Enter': [['chat/composer.js', /if \(isSendKey\(e, sendKeyNow\(\)\)\)/]],
  // A new line is the textarea's own Enter / Shift+Enter once isSendKey says no.
  'Shift+Enter': [['chat/composer.js', /if \(isSendKey\(e, sendKeyNow\(\)\)\)/]],
};

const listedKeys = (sendKey) => shortcutList(sendKey).flatMap(([, rows]) => rows.map(([key]) => key));

test('every listed shortcut, for both send-key settings, has a known handler (static check)', () => {
  for (const sendKey of ['enter', 'ctrl-enter']) {
    for (const key of listedKeys(sendKey)) {
      assert.ok(HANDLERS[key], `the shortcut list names ${key}, which this test does not know: add its handler here`);
    }
  }
});

test('each shortcut handler is still in the page code (static check, keys are not pressed)', () => {
  for (const [key, places] of Object.entries(HANDLERS)) {
    for (const [file, pattern] of places) {
      assert.match(src(file), pattern, `${key}: no handler matching ${pattern} in js/${file}`);
    }
  }
});

test('the shortcuts dialog is reachable from the palette', () => {
  assert.match(src('chat/commands.js'), /id: 'help:shortcuts'/);
});
