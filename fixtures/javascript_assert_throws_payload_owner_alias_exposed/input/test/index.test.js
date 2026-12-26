'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { parse, parse: parseHeader, parseStrict } = require('../index.js')

test('parse lowercases and its alias rejects a bare type', () => {
  assert.strictEqual(parse('Text/HTML'), 'text/html')
  assert.throws(() => parseHeader('text'), { message: 'invalid media type' })
})
