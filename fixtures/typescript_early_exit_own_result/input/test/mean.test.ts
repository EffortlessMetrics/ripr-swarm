import { describe, it, expect } from 'vitest';
import { mean } from '../src/mean';

describe('mean', () => {
  it('averages', () => {
    expect(mean([2, 4])).toBe(3);
  });

  it('is zero for an empty list', () => {
    expect(mean([])).toBe(0);
  });
});
