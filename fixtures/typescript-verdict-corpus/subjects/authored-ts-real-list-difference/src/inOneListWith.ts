import { last } from './last';
import { uniqueWith } from './uniqueWith';
import { withoutWith } from './withoutWith';

/**
 * The values that `same` finds in exactly one of the lists.
 *
 * @example
 * inOneListWith([{ id: 1 }, { id: 2 }], [{ id: 2 }, { id: 3 }], (a, b) => a.id === b.id);
 * // Returns [{ id: 1 }, { id: 3 }]
 */
export function inOneListWith<T>(...values: Array<T[] | ((a: T, b: T) => boolean)>): T[] {
  const same = last(values) as (a: T, b: T) => boolean;
  const lists = values.slice(0, -1) as T[][];

  if (lists.length < 2) {
    return [...lists[0]];
  }

  const only = lists.map((list, i) => withoutWith(list, lists.filter((_, index) => index !== i), same));

  return uniqueWith(only.flat(), same);
}
