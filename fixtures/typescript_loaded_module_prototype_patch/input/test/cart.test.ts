import { expect, test } from 'vitest';
import { Cart } from '../src/cart';
import '../src/plugin';

test('first returns the first entry', () => {
  const cart = new Cart(['a', 'b']);
  expect(cart.first()).toBe('a');
});
