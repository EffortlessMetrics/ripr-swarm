'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { parse } = require('../index.js')

test('parse rejects an empty header', () => {
  assert.throws(() => parse(''), new TypeError('invalid media type'))
})
