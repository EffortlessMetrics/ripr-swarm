import { render } from '@testing-library/react'
import { expect, it } from 'vitest'
import Facebook from '../src/Facebook'

it('names the image', () => {
  const { container } = render(<Facebook />)
  expect(container.textContent).toBe('Loading...')
})
