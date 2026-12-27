'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { setPriority } = require('../index.js')

test('setPriority on a missing id throws', () => {
  assert.throws(() => setPriority(['a'], 'b'), { name: 'ReferenceError', message: 'No item with the id "b" exists.' })
})
