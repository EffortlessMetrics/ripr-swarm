import { describe, expect, it } from 'vitest';
import { max } from '../src/max';

describe('max', () => {
  it('accepts a value in range', () => {
    expect(max(5, 5)).toBe(true);
  });
});
