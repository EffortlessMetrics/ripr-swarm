const test = require('node:test')
const assert = require('node:assert')
const codes = require('../src/k')

test('A is 501', () => {
  assert.strictEqual(codes.A, 501)
})
