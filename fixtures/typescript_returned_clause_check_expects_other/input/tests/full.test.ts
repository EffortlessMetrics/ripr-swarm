import { expect, test } from 'vitest';
import { isFull } from '../src';

test('a record with a key is full', () => {
  expect(isFull({ a: 1 })).toBe(true);
  expect(isFull({ a: undefined })).toBe(true);
  expect(isFull({})).toBe(false);
});
