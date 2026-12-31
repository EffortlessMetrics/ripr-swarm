export function f(n: number): number {
  let rounds = 0;
  while (n > 10) {
    n -= 10;
    rounds += 2;
  }
  return rounds;
}
