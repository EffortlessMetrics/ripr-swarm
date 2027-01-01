'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { Parser, parse: parseHeader } = require('../index.js')

test('parser lowercases and the free parse rejects a bare type', () => {
  const parser = new Parser()
  assert.strictEqual(parser.parse('Text/HTML'), 'text/html')
  assert.strictEqual(parseHeader('a/b'), 'a/b')
  assert.throws(() => parseHeader('text'), { message: 'invalid media type' })
})
