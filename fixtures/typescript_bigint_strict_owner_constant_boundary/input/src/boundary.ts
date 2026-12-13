export const LIMIT = 4n;

export function pickOwnerConst(x: number | bigint): string {
  if (x === LIMIT) {
    return "a";
  }
  return "b";
}
