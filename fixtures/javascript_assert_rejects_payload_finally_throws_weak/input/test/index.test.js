'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { parse } = require('../index.js')

test('parse lowercases and a finally callback replaces its rejection', async () => {
  assert.strictEqual(await parse('Text/HTML'), 'text/html')
  const pending = parse('text')
  await assert.rejects(pending.finally(() => { throw new TypeError('invalid media type') }), { message: 'invalid media type' })
})
