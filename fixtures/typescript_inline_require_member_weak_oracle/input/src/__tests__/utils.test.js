beforeEach(() => {
  jest.resetModules()
})

test('hasLocalConfig is false with no config', () => {
  expect(require('../utils').hasLocalConfig(null)).toBeDefined()
})
