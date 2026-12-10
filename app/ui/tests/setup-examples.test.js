import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = (path) => readFileSync(new URL('../../../' + path, import.meta.url), 'utf8');

test('H4 setup examples use portable benchmark tags, hardware wording and paths', () => {
  const bench = read('bench/README.md');
  assert.ok(bench.includes('draft-probe --model "<bench tag>,<bench tag>"'));
  const design = read('docs/architecture/2026-12-10-effort-and-permissions.md');
  assert.match(design, /mid-range graphics card/);
  assert.doesNotMatch(design, /\b\d+ GB (?:consumer )?GPU\b/);
  const contract = read('docs/architecture/2026-12-09-phase2c-chat-contract.md');
  assert.ok(contract.includes('C:\\Users\\me\\project'));
});
