export function reserve(n: number): number[] {
  if (n >= 10) throw new RangeError("too big");
  return [...new Array(n)].map((_, i) => i);
}
