import test from 'node:test'
import assert from 'node:assert'
import { safeParse } from '../src/safe.js'

test('parses valid json', () => {
  assert.deepStrictEqual(safeParse('{"a":1}'), { a: 1 })
})

test('returns undefined for text that is not json', () => {
  assert.strictEqual(safeParse('{a:1}'), undefined)
})
