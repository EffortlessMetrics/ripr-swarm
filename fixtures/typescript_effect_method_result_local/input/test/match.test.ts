import { describe, expect, it } from 'vitest';
import { match } from '../src/match';

describe('match', () => {
  it('returns the first handler', () => {
    const res = match(1)
      .with('a', 'good')
      .with('b', 'bad')
      .exhaustive();
    expect(res).toBe('good');
  });
});
