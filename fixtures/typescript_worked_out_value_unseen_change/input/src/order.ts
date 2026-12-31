export function order(xs: number[]): number[] {
  return [...xs].sort((a, b) => b - a);
}
