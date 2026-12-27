import { describe, expect, it } from 'vitest';
import { max } from '../src/max';

describe('max', () => {
  it('accepts a value in range', () => {
    expect(max(3, 5)).toBe(true);
  });
});
