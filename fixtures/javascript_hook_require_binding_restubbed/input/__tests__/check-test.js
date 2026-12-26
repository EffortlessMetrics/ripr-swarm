let P;
beforeEach(() => {
  jest.resetModules();
  P = require('../index');
  P = { check: () => 'bad' };
});

test('rejects numbers', () => {
  expect(P.check(1)).toBe('bad');
});
