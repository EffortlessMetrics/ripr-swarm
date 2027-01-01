const { test } = require('node:test');
const assert = require('node:assert/strict');
const Negotiator = require('../lib/negotiator');
test('first is a method', () => {
  assert.strictEqual(typeof new Negotiator(['a', 'b']).first, 'function');
});
