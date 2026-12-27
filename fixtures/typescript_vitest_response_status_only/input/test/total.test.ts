import { describe, it, expect } from 'vitest';
import { total } from '../src/total';

describe('total', () => {
  it('answers', async () => {
    expect((await total(2)).status).toBe(200);
  });
});
