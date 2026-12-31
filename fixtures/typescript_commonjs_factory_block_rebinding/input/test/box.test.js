const box = require('../src/box')

test('toJSON', () => {
  const b = box(1)
  expect(b.toJSON()).toBe(2)
})
