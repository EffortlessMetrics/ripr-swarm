'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { first } = require('..')

test('the table starts with 1', function () {
  assert.strictEqual(first(), 1)
})
