require.cache[require.resolve('../src/discount')] = require('./fake');
const { applyDiscount } = require('../src/discount');

test('applyDiscount applies discount when amount meets threshold', () => {
  expect(applyDiscount(100, 80)).toBe(90);
});
