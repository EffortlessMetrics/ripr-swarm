import { expect, test } from 'vitest';
import { price } from './fee';

test('price', () => {
  expect(price(12.5)).toBe('12.5');
});
