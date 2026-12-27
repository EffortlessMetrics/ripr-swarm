const wrap = require('../src/wrap.js');

test('adds', () => {
  expect(wrap(1, 5)).toBe(6);
});
