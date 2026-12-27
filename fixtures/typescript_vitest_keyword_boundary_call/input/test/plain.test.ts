import { describe, it, expect } from 'vitest';
import { isPlain } from '../src/plain';

describe('isPlain', () => {
  it('knows the letters', () => {
    expect(isPlain("a")).toBe(true);
    expect(isPlain("c")).toBe(false);
  });
});
