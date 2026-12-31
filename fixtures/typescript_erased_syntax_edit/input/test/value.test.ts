import { expect, test } from 'vitest'
import { label, missing, next, price } from '../src/value'

test('values', () => {
  expect(missing('x')).toBeUndefined()
  expect(label()).toEqual({ kind: 'a' })
  expect(next(1)).toBe(2)
  expect(price(50)).toBe(50)
  expect(price(200)).toBe(190)
})
