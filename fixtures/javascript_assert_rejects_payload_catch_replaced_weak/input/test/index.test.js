'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { parse, parseStrict } = require('../index.js')

test('parse lowercases and a catch replaces its rejection', async () => {
  assert.strictEqual(await parse('Text/HTML'), 'text/html')
  const pending = parse('text')
  await assert.rejects(pending.catch(() => parseStrict('')), { message: 'invalid media type' })
})
