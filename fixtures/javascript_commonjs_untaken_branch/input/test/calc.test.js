const test = require('node:test');
const assert = require('node:assert');
const { price } = require('../lib/calc');
test('p', () => {
  assert.strictEqual(price(2), 4);
});
