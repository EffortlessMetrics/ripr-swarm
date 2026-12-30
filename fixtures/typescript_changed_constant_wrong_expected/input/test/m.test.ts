import { expect, it } from 'vitest';
import { f } from '../src/m';

it('expects a string neither version returns', () => {
  expect(f(11)).toBe('zz');
});

it('expects a promise from a synchronous call', async () => {
  await expect(f(11)).resolves.toBe('n');
});
