import { expect, it } from 'vitest';
import { inRange } from '../src/inRange';

it('accepts values inside', () => {
  expect(inRange(3, 0, 5)).toBe(true);
});

it('rejects values above', () => {
  expect(inRange(7, 0, 5)).toBe(false);
});
