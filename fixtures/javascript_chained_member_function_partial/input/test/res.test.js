const { test } = require('node:test');
const assert = require('node:assert/strict');
const res = require('../lib/res');
test('header joins a field and value', () => {
  assert.strictEqual(res.header('a', 'b'), 'a:b');
});
