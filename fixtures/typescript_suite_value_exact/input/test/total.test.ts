import { describe, expect, test } from 'vitest'
import { total } from '../src/total'

describe('total', () => {
  const amount = total([10, 20], 5)

  test('adds shipping', () => {
    expect(amount).toBe(35)
  })
})
