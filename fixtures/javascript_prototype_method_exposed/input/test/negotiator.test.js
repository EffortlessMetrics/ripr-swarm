const { test } = require('node:test');
const assert = require('node:assert/strict');
const Negotiator = require('../lib/negotiator');
test('first returns the first item', () => {
  assert.strictEqual(new Negotiator(['a', 'b']).first(), 'a');
});
test('first through a bound instance', () => {
  const negotiator = new Negotiator(['a', 'b']);
  assert.strictEqual(negotiator.first(), 'a');
});
