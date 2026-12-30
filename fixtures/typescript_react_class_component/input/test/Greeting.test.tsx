import { render } from '@testing-library/react'
import { expect, it } from 'vitest'
import { Greeting } from '../src/Greeting'

it('greets a stranger', () => {
  const { container } = render(<Greeting />)
  expect(container.textContent).toBe('Hello stranger')
})
