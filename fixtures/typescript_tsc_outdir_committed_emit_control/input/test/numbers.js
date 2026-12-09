import inspectNumber from '../lib/index.js'
import { expect } from 'chai'

describe('numbers', () => {
  it('returns 0 as +0', () => {
    expect(inspectNumber(0)).to.equal('+0')
  })
})
