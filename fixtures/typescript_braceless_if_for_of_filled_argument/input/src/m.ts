export function sum(xs: number[]): number {
  let t = 0;
  if (xs) for (const x of xs) {
    t += x * 3;
  }
  return t;
}
