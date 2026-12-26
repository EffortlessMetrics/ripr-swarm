import { describe, it, expect } from 'vitest';
import { discount } from '../src/pricing';

describe('discount', () => {
  it('gives 20 at five years', () => {
    expect(discount(5)).toBe(20);
  });
});
