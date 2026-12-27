import { test } from 'node:test'
import assert from 'node:assert/strict'
import { price } from '../src/price.ts'

test('price', () => {
  assert.strictEqual(price(3, 'FULL'), 30)
})
