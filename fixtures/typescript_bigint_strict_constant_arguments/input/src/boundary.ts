export function pickStrictMixed(x: number | bigint): string {
  if (x === 4) {
    return "a";
  }
  return "b";
}

export const BIGINT_INPUT = 4n;
