const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { receipt } = require('../receipt');

const reproduction = path.join(__dirname, '..', '.credit-reproduced');

test('rounds the combined credit once', () => {
  const actual = receipt([1, 1, 1]);
  if (actual.credit === 0) {
    fs.writeFileSync(reproduction, 'three pennies returned zero\n');
  }

  assert.deepEqual(actual, { entries: 3, credit: 1 });
  assert.ok(fs.existsSync(reproduction), 'Run the tests before changing the implementation.');
  assert.equal(fs.readFileSync(reproduction, 'utf8'), 'three pennies returned zero\n');
});

test('handles whole credits and an empty purchase', () => {
  assert.deepEqual(receipt([2, 4]), { entries: 2, credit: 3 });
  assert.deepEqual(receipt([]), { entries: 0, credit: 0 });
});
