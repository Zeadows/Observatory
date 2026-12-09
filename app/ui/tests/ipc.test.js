// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// S7b regression run (review 07 G12, inventory 08 §5): every command name the page invokes is a
// command the core declares (app/src-tauri/build.rs COMMANDS, which a Rust test keeps equal to
// main.rs and the capabilities). This catches a renamed or removed command, which otherwise fails
// only at run time in the window. Argument names are not checked here.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ui = fileURLToPath(new URL('..', import.meta.url));
const build = readFileSync(join(ui, '..', 'src-tauri', 'build.rs'), 'utf8');
const declared = new Set(
  build.split('const COMMANDS')[1].split('];')[0]
    .split('\n').map((l) => l.trim()).filter((l) => l.startsWith('"'))
    .map((l) => l.replace(/[",]/g, '')),
);

function pageInvokes() {
  const found = new Map();
  for (const rel of readdirSync(join(ui, 'js'), { recursive: true })) {
    if (!String(rel).endsWith('.js')) continue;
    const text = readFileSync(join(ui, 'js', String(rel)), 'utf8');
    for (const m of text.matchAll(/invoke\(\s*['"]([a-z_]+)['"]/g)) {
      if (!found.has(m[1])) found.set(m[1], String(rel));
    }
  }
  return found;
}

test('the core declares a plausible command list', () => {
  assert.ok(declared.size > 60, `only ${declared.size} commands read from build.rs`);
});

test('every command the page invokes by name is declared by the core', () => {
  const invoked = pageInvokes();
  assert.ok(invoked.size > 40, `only ${invoked.size} invoked command names found`);
  for (const [name, file] of invoked) {
    assert.ok(declared.has(name), `js/${file} invokes "${name}", which build.rs does not declare`);
  }
});
