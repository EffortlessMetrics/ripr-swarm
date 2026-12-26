'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { parse, parseStrict } = require('../index.js')
const { parse: parseHeader } = require('../other.js')

test('parse lowercases and another module rejects a bare type', () => {
  assert.strictEqual(parse('Text/HTML'), 'text/html')
  assert.throws(() => parseHeader('text'), { message: 'invalid media type' })
})
