import { expect, test } from 'vitest'
import { Hooks } from '../src/hooks'

test('runs hooks in registration order', () => {
  const hooks = new Hooks()
  const order: string[] = []
  hooks.hook('a', () => {
    order.push('first')
  })
  hooks.hook('b', () => {
    order.push('second')
  })
  hooks.run()
  expect(order).toEqual(['first', 'second'])
})
