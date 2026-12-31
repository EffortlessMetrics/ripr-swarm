import { expect, test } from 'vitest';
import { price } from './fee';

test('price', () => {
  expect(price(1.5)).toBe('1.50');
});
