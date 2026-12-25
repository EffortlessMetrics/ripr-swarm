import { expect, it } from 'vitest'
import { label } from '../src/label'

it('labels a positive number', () => {
  expect(label(5)).toBe('pos:5')
})

it('labels zero', () => {
  expect(label(0)).toBeTruthy()
})
