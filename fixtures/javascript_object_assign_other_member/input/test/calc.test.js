const test = require('node:test');
const assert = require('node:assert');
const calc = require('../lib/calc');
Object.assign(calc, { other: () => 6 });
test('price', () => {
  assert.strictEqual(calc.price(2), 6);
});
