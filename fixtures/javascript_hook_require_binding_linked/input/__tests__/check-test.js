let P;
beforeEach(() => {
  jest.resetModules();
  P = require('../index');
});

test('rejects numbers', () => {
  expect(P.check(1)).toBe('bad');
});
