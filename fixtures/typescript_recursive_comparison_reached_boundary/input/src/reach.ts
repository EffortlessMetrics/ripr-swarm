export function canReach(n: number): boolean {
  return n === 1 || (n > 1 && canReach(n - 2));
}
