import { beforeEach, describe, expect, it } from 'vitest';
import { label } from '../src/label';

describe('label', () => {
  beforeEach((ctx) => {
    expect(ctx.task.name).toContain('ten');
  });

  it('reads ten as big', () => {
    expect(label(10)).toBe('big');
  });
});
