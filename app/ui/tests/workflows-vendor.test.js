// The vendored canvas library is exactly the file SOURCE.txt records, and nothing else is shipped
// with it.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const dir = join(dirname(fileURLToPath(import.meta.url)), '..', 'vendor', 'litegraph');

test('litegraph 0.17.2 is shipped as recorded: one unmodified module and its MIT licence', () => {
  const manifest = readFileSync(join(dir, 'SOURCE.txt'), 'utf8');
  assert.match(manifest, /@comfyorg\/litegraph 0\.17\.2 \(MIT/);
  assert.match(manifest, /sha512-6O\+PSu80Tycj4NkYyLv\/r7tS5V1JDVnSZLUglXCwDTPDJbjqyyNWjSUuLTFpvNOMuK\+iPYMmuOWazBcYx\/Rd6w==/);
  const listed = new Map([...manifest.matchAll(/^([0-9a-f]{64})  (\S+)$/gm)].map((m) => [m[2], m[1]]));
  assert.deepEqual(readdirSync(dir).filter((f) => f !== 'SOURCE.txt').sort(), ['LICENSE', 'litegraph.es.js']);
  assert.deepEqual([...listed.keys()].sort(), ['LICENSE', 'litegraph.es.js']);
  for (const [file, sha] of listed) {
    assert.equal(createHash('sha256').update(readFileSync(join(dir, file))).digest('hex'), sha, file);
  }
  assert.match(readFileSync(join(dir, 'LICENSE'), 'utf8'), /Copyright \(C\) 2013 by Javi Agenjo[\s\S]*Permission is hereby granted/);
});
