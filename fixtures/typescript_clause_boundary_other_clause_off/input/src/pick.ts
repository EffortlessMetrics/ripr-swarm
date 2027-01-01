export function pick(x: number, enabled: boolean): string {
  if (x >= 5 && enabled) return "a";
  return "b";
}
