function count(n: number): string {
  if (n >= 100) {
    return `${Math.round(n / 100)}H`;
  }
  return `${n}u`;
}

export function show(n: number): string {
  return count(n);
}
