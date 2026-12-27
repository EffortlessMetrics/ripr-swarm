const test = require('node:test');
const assert = require('node:assert');
const { price } = require('../lib/calc');

test('price', () => {
  assert.strictEqual(price(2), 6);
});
