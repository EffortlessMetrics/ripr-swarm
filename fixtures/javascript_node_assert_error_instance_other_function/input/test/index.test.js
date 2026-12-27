'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { parse, parseStrict } = require('../index.js')

test('parse lowercases and strict rejects empty', () => {
  assert.strictEqual(parse('Text/HTML'), 'text/html')
  assert.throws(() => parseStrict(''), new TypeError('invalid media type'))
})
