export const units = ["one"];

export function plural(x: number): string {
  if (x === 1) return "one";
  return x + "s";
}
