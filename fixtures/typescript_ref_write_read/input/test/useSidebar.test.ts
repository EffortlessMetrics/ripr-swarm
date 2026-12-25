import { expect, test } from 'vitest'
import { useSidebar } from '../src/useSidebar'

test('toggles', () => {
  const { sidebar, toggle } = useSidebar({ value: '' })
  toggle()
  expect(sidebar.value).toBe(true)
})

test('reads the query', () => {
  expect(useSidebar({ value: 'true' }).sidebar.value).toBe(true)
})
