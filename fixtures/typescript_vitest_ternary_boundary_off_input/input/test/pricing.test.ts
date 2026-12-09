import { describe, it, expect } from 'vitest';
import { discount } from '../src/pricing';

describe('discount', () => {
  it('gives 20 at six years', () => {
    expect(discount(6)).toBe(20);
  });
});
