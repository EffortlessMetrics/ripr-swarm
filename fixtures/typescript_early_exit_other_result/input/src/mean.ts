export function mean(xs: number[]): number {
  const n = xs.length;
  if (n === 0) {
    return -1;
  }
  let total = 0;
  for (const x of xs) {
    total += x;
  }
  return Number.parseFloat((total / n).toPrecision(12));
}
