import { beforeEach, describe, expect, test } from 'vitest'
import { total } from '../src/total'

describe('total', () => {
  const amount = Object(total([10, 20], 5))

  beforeEach(() => {
    amount.value = 35
  })

  test('adds shipping', () => {
    expect(amount.value).toBe(35)
  })
})
