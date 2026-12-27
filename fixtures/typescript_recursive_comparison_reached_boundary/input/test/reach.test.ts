import { describe, expect, it } from 'vitest';
import { canReach } from '../src/reach';

describe('reach', () => {
  it('reaches zero from an even number', () => {
    expect(canReach(4)).toBe(true);
  });
});
