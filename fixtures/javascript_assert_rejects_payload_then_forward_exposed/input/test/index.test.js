'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { parse, parseStrict } = require('../index.js')

test('parse lowercases and rejects a bare type through then', async () => {
  assert.strictEqual(await parse('Text/HTML'), 'text/html')
  const pending = parse('text')
  await assert.rejects(pending.then(v => v), { message: 'invalid media type' })
})
