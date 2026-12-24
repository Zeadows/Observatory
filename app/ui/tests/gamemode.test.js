// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// The Game mode notice names the program that started it.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { gameModeView, gameTriggerText } from '../js/gamemodefmt.js';

test('an active notice says which program triggered Game mode and why', () => {
  const full = { program: 'owlhunt.exe', reason: 'full_screen' };
  assert.equal(gameModeView('active', full).detail,
    'Game mode is active because owlhunt.exe is full screen. Chat work pauses between steps and resumes automatically.');
  assert.match(gameModeView('unloaded', { ...full, reason: 'graphics' }).detail,
    /because owlhunt\.exe is using the graphics card heavily\. No local models are loaded now\./);
  assert.equal(gameModeView('unload_failed', full).active, true);
});

test('without a program the notice still reads cleanly, and ready remembers the last one', () => {
  assert.equal(gameTriggerText(null), '');
  assert.equal(gameModeView('active').detail,
    'Game mode is active. Chat work pauses between steps and resumes automatically.');
  assert.deepEqual(gameModeView('ready'), { active: false, detail: 'Game mode is ready.' });
  assert.equal(gameModeView('ready', { program: 'owlhunt.exe', reason: 'graphics' }).detail,
    'Game mode is ready. It was last started by owlhunt.exe.');
  assert.equal(gameModeView('off', { program: 'owlhunt.exe' }).detail, 'Game mode is off.');
  assert.equal(gameModeView('nonsense'), null);
});

test('the preview bundle knows the module, before main.js uses it', () => {
  const bundle = readFileSync(fileURLToPath(new URL('../../preview/bundle.py', import.meta.url)), 'utf8');
  assert.ok(bundle.indexOf("'js/gamemodefmt.js'") > 0);
  assert.ok(bundle.indexOf("'js/gamemodefmt.js'") < bundle.indexOf("'js/main.js'"));
});
