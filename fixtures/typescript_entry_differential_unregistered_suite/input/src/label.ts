function count(n: number): string {
  if (n >= 100) {
    return `${Math.round(n / 100)}H`;
  }
  return `${n}u`;
}

export function show(n: number, long?: boolean): string {
  if (long) {
    return `${n} units`;
  }
  return count(n);
}
