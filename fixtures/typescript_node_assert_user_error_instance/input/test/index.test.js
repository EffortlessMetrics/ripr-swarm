'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { parse, ParseError } = require('../index.js')

test('parse rejects a header without a slash', () => {
  assert.throws(() => parse('text'), new ParseError('invalid media type'))
})
