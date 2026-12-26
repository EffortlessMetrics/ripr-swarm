import { act, renderHook } from '@testing-library/react'
import { expect, it } from 'vitest'
import { useLock } from '../src/useLock'

it('bumps', () => {
  const { result } = renderHook(() => useLock())
  act(() => {
    result.current.bump()
  })
  expect(result.current.locked).toBe(true)
})
