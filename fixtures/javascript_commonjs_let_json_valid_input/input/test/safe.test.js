'use strict'
const test = require('node:test')
const assert = require('node:assert')
let { safeParse } = require('../src/safe.js')

test('parses valid json', () => {
  assert.deepStrictEqual(safeParse('{"a":1}'), { a: 1 })
})
