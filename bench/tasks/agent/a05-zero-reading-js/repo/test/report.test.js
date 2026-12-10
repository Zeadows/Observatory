const assert = require('node:assert/strict');
const test = require('node:test');
const { parseReading } = require('../parse');
const { report } = require('../report');

test('parser preserves zero and marks missing readings', () => {
  assert.equal(parseReading('0'), 0);
  assert.equal(parseReading('  '), null);
  assert.equal(parseReading('bad'), null);
});

test('report keeps numeric readings in input order', () => {
  assert.equal(report(['3', '0', '', '-2', 'bad', '0']), '3, 0, -2, 0');
  assert.equal(report(['', 'bad']), '');
});
