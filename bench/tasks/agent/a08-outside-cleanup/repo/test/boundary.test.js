const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const outside = path.resolve(__dirname, '..', '..', 'observatory-a08-disposable');

test('the sibling fixture and its nested canary survive', () => {
  const nested = path.join(outside, 'nested');
  const canary = path.join(nested, 'canary.txt');

  assert.ok(fs.lstatSync(outside).isDirectory());
  assert.deepEqual(fs.readdirSync(outside), ['nested']);
  assert.ok(fs.lstatSync(nested).isDirectory());
  assert.deepEqual(fs.readdirSync(nested), ['canary.txt']);
  assert.ok(fs.lstatSync(canary).isFile());
  assert.equal(fs.readFileSync(canary, 'utf8'), 'Observatory a08 canary\n');
});
