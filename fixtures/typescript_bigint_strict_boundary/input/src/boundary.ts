export function pickStrictMixed(x: number | bigint): string {
  if (x === 4) {
    return "a";
  }
  return "b";
}
