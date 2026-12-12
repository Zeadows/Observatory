const assert = require("node:assert/strict");
const path = require("node:path");
const { test } = require("node:test");
const { calculateTip } = require(path.join(process.cwd(), "tip.js"));

test("includes the tip, splits the total and rounds to cents", () => {
  assert.equal(calculateTip(83.37, 18, 3), 32.79);
  assert.equal(calculateTip(5, 0, 3), 1.67);
  assert.equal(calculateTip(0, 10, 2), 0);
});

test("rejects invalid numbers of people and negative amounts", () => {
  for (const args of [[-1, 5, 2], [1, -5, 2], [1, 5, 0], [1, 5, 1.5]]) {
    assert.equal(calculateTip(...args), null);
  }
});
