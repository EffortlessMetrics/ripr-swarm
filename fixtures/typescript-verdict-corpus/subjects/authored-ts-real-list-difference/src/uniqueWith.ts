/** The values of `list` without the ones that `same` finds earlier in it. */
export function uniqueWith<T>(list: readonly T[], same: (a: T, b: T) => boolean): T[] {
  const kept: T[] = [];

  for (let i = 0; i < list.length; i++) {
    if (kept.every(value => !same(value, list[i]))) {
      kept.push(list[i]);
    }
  }

  return kept;
}
