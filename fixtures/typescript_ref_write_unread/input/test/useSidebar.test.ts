import { expect, test } from 'vitest'
import { useSidebar } from '../src/useSidebar'

test('toggles', () => {
  const query = { value: 'false' }
  const { toggle } = useSidebar(query)
  toggle()
  expect(query.value).toBe('true')
})

test('reads the query', () => {
  expect(useSidebar({ value: 'true' }).sidebar.value).toBe(true)
})
