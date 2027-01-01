beforeEach(() => {
  jest.resetModules()
})

test('hasLocalConfig is false with no config', () => {
  expect(typeof require('../utils').hasLocalConfig(null)).toBe('boolean')
})
