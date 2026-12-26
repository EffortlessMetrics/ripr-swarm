import { expect, test } from 'vitest'
import { History } from '../src/history'

test('starts with the wide limit', () => {
  expect(new History().limit).toBe(20)
})
