'use strict'
const test = require('node:test')
const assert = require('node:assert')
const safeParse = require('../src/safe.js').safeParse

test('parses valid json', () => {
  assert.deepStrictEqual(safeParse('{"a":1}'), { a: 1 })
})

test('returns undefined for text that is not json', () => {
  assert.strictEqual(safeParse('{a:1}'), undefined)
})
