const { Basket } = require('../src/cart');

describe('Basket', () => {
  test('takes five off at the threshold', () => {
    expect(new Basket().total(50)).toBe(45);
  });
});
