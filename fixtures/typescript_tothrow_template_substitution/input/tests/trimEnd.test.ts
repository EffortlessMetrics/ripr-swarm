import { expect, it } from 'vitest';
import { trimEnd } from '../src/trimEnd';

it('trims', () => {
  expect(trimEnd('hello--', '-')).toBe('hello');
});

it('throws on multi-char', () => {
  expect(() => trimEnd('hello', 'ab')).toThrow(`The ${"'chars'"} parameter should be a single character string.`);
});
