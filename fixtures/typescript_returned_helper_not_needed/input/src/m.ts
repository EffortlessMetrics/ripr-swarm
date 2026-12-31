export function uniqueWith<T>(list: T[], same: (a: T, b: T) => boolean): T[] {
  const kept: T[] = [];
  for (const item of list) {
    if (!kept.some((other) => same(item, other))) {
      kept.push(item);
    }
  }
  return kept;
}

export function joinLists<T>(left: T[], right: T[], same: (a: T, b: T) => boolean): T[] {
  const all = left.concat(right);
  return uniqueWith(all, same);
}
