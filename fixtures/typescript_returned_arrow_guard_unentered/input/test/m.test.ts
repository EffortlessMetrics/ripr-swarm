import { test, expect } from 'vitest';
import { setOf } from '../src/m.js';
test('d', () => {
  expect(setOf().match(new Set([1]))).toEqual({ matched: false });
});
