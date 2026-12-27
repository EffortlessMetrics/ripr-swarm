const { test } = require('node:test');
const assert = require('node:assert/strict');
const Negotiator = require('../lib/negotiator');
test('last returns the last item', () => {
  assert.strictEqual(new Negotiator(['a', 'b']).last(), 'b');
});
