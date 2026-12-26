import { describe, expect, it } from 'vitest';
import { record } from '../src/index';

describe('record', () => {
  it('matches objects', () => {
    const result = record(1).match({ a: 1 });
    expect(result).toEqual({ matched: true });
  });
  it('rejects null', () => {
    expect(record(1).match(null)).toEqual({ matched: false });
  });
});
