const { test } = require('node:test')
const assert = require('node:assert')
const { status } = require('../lib/v')
test('default status', () => {
  const fakeName = 'fake-plugin'
  require.cache['unrelated-fake-key'] = { exports: 1 }
  require.cache[fakeName] = { exports: 1 }
  assert.strictEqual(status({}), 400)
})
