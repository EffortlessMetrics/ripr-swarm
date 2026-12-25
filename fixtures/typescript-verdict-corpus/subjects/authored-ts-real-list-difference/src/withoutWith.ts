/** The values of `list` that `same` finds in none of `others`. */
export function withoutWith<T>(list: readonly T[], others: readonly T[][], same: (a: T, b: T) => boolean): T[] {
  return list.filter(value => others.every(other => other.every(item => !same(value, item))));
}
