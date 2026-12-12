import { expect, test } from 'vitest';
import { clamp } from '../src/clamp.js';

test('clamps low', () => {
  expect(clamp(-5, 0, 10)).toBe(-1);
});
