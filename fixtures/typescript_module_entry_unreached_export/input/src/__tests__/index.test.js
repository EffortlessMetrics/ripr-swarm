const {other} = require('../index')

test('other is identity', () => {
  expect(other('A')).toBe('A')
})
