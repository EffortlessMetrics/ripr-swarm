import { describe, it, expect } from 'vitest';
import { label } from '../src/label';

describe('label', () => {
  it('names a value', () => {
    expect(label(null)).toBe("none");
    expect(label("a")).toBe("some");
  });
});
