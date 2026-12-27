import { positiveZero } from './positiveZero';

/**
 * The values whose key is in exactly one of the lists.
 *
 * @example
 * inOneListBy([{ id: 1 }, { id: 2 }], [{ id: 2 }, { id: 3 }], item => item.id);
 * // Returns [{ id: 1 }, { id: 3 }]
 */
export function inOneListBy<T>(first: T[], second: T[], keyOf: (value: T) => unknown): T[] {
  const lists = [first, second];
  const firsts = new Map<unknown, T>();
  const all = [...first, ...second];

  for (let i = 0; i < all.length; i++) {
    if (!firsts.has(keyOf(all[i]))) {
      firsts.set(keyOf(all[i]), all[i]);
    }
  }

  const shared = (key: unknown) => lists.every(list => list.some(value => keyOf(value) === key));

  return [...firsts].filter(([key]) => !shared(key)).map(([, value]) => positiveZero(value));
}
