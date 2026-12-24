import { describe, expect, it } from 'vitest';
import { day } from '../src/day';

describe('day', () => {
  it('returns the next day', () => {
    const result = day(0);
    expect(result).toBe(1);
  });
});
