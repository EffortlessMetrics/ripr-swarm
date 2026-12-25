import { render } from '@testing-library/react'
import { expect, it } from 'vitest'
import { useGreeting } from '../src/useGreeting'

function Probe() {
  return <p>{useGreeting()}</p>
}

it('greets a stranger', () => {
  const { container } = render(<Probe />)
  expect(container.textContent).toBe('Hello stranger')
})
