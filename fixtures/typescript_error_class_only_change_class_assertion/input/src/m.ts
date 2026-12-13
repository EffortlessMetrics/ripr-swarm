export function check(n: number): number {
  if (n < 0) {
    throw new TypeError("negative value");
  }
  return n;
}
