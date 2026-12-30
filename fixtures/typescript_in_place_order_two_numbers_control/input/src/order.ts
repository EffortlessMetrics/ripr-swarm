export function order(xs: number[]): number[] {
  const out = [...xs];
  out.reverse();
  return out;
}
