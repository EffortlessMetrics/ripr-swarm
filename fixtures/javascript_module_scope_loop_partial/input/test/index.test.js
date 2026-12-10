'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { isObsText } = require('..')

test('0xff is obs-text', function () {
  assert.strictEqual(isObsText('\xff'), true)
})
