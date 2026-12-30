const test = require('node:test')
const assert = require('node:assert')
const codes = require('../src/k')

test('B is 1', () => {
  assert.strictEqual(codes.B, 1)
})
