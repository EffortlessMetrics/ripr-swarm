const {rank} = require('../index')

test('rank is case insensitive', () => {
  expect(rank('A', 'a')).toBe(true)
})
