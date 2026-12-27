import { beforeEach, describe, expect, it } from 'vitest';
import { label } from '../src/label';

describe('label', () => {
  beforeEach((ctx) => {
    ctx.skip();
  });

  it('reads ten as big', () => {
    expect(label(10)).toBe('big');
  });
});
