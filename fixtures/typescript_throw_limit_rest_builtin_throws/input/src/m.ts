export function reserve(n: number): unknown[] {
  if (n >= 10) throw new RangeError("Invalid size");
  return new Array(9 - n);
}
