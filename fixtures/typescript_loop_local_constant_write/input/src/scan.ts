export function countBeforeClose(text: string): number {
  let count = 0;
  let closed = false;
  for (const ch of text) {
    if (ch === "]") {
      closed = false;
    }
    if (!closed && ch === ",") {
      count += 1;
    }
  }
  return count;
}
