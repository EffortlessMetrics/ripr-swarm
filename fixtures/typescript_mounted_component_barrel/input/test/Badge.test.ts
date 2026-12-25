import { mount } from '@vue/test-utils'
import { expect, it } from 'vitest'
import { Badge } from '../src'

it('renders nothing for zero', () => {
  const wrapper = mount(Badge, { props: { count: 0 } })
  expect(wrapper.find('.badge').exists()).toBe(false)
})
