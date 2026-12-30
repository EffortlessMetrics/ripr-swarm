export function max(value: number, threshold: number) {
  return value < threshold || `Expected at most ${threshold}`;
}
