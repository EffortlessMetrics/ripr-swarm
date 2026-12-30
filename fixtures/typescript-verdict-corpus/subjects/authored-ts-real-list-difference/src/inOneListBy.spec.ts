import { describe, expect, it } from 'vitest';
import { inOneListBy } from './inOneListBy';

describe('inOneListBy', () => {
  it('should return the values of only one list', () => {
    expect(inOneListBy([2, 1], [2, 3], value => value)).toEqual([1, 3]);
  });

  it('should return an empty array for equal lists', () => {
    expect(inOneListBy([1, 2], [2, 1], value => value)).toEqual([]);
  });

  it('should return an array of unique values', () => {
    expect(inOneListBy([1, 1, 2, 5], [2, 2, 5, 4], value => value)).toEqual([1, 4]);
  });

  it('should compare the keys', () => {
    expect(inOneListBy([2.1, 1.2], [2.3, 3.4], Math.floor)).toEqual([1.2, 3.4]);
    expect(inOneListBy([{ x: 1 }], [{ x: 2 }, { x: 1 }], item => item.x)).toEqual([{ x: 2 }]);
  });
});
