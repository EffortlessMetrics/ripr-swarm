import { describe, it, expect } from 'vitest';
import { Counter } from '../src/counter';

describe('Counter', () => {
  it('adds the step', () => {
    const c = new Counter();
    expect(c.inc(1)).toBe(1);
  });
});
