import { mount } from '@vue/test-utils'
import { expect, it } from 'vitest'
import Counter from '../src/Counter.vue'

it('renders one item', () => {
  expect(mount(Counter, { props: { count: 1 } }).text()).toBe('1 item')
})
