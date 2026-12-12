'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { parse, parseStrict } = require('../index.js')

test('parse lowercases and rejects a header without a slash', () => {
  assert.strictEqual(parse('Text/HTML'), 'text/html')
  assert.throws(() => parse('text'), { message: 'invalid media type' })
  assert.strictEqual(parseStrict('a'), 'a')
})
