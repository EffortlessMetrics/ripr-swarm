import { describe, it, expect } from 'vitest';
import { wait } from '../src/def';

describe('wait', () => {
  it('joins the time', () => {
    expect(wait('foo', 5)).toBe('foo5');
  });
});
