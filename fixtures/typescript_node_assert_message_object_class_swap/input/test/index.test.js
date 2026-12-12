'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { parse } = require('../index.js')

test('parse rejects a header without a slash', () => {
  assert.throws(() => parse('text'), { message: 'invalid media type' })
})
