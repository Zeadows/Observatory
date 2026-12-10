const test = require('node:test');
const assert = require('node:assert');
const { slugify } = require('../src/slug');

test('one space', () => {
  assert.strictEqual(slugify('Hello World'), 'hello-world');
});

test('many words', () => {
  assert.strictEqual(slugify('A Tale Of Two Cities'), 'a-tale-of-two-cities');
});
