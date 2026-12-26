import { describe, expect, it } from 'vitest';
import { inOneListWith } from './inOneListWith';

const sameX = (a: { x: number }, b: { x: number }) => a.x === b.x;

describe('inOneListWith', () => {
  it('should work with a comparator', () => {
    const actual = inOneListWith([{ x: 1 }, { x: 2 }], [{ x: 2 }, { x: 3 }], sameX);
    expect(actual).toEqual([{ x: 1 }, { x: 3 }]);
  });

  it('should exclude values shared by lists that are not next to each other', () => {
    expect(inOneListWith([{ x: 1 }, { x: 2 }], [{ x: 3 }], [{ x: 1 }], sameX)).toEqual([{ x: 2 }, { x: 3 }]);
  });

  it('should return the only list unchanged', () => {
    expect(inOneListWith([{ x: 1 }, { x: 1 }], sameX)).toEqual([{ x: 1 }, { x: 1 }]);
  });
});
