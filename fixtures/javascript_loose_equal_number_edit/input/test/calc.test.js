const test = require('node:test');
const assert = require('node:assert');
const { price } = require('../lib/calc');
test('t', () => {
  assert.equal(price(2), 6);
});
