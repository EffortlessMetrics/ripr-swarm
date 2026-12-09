export function tier(p: number): string {
  if (p < 10) {
    return "base" + p;
  }
  return "BIG" + p;
}
