export function hasClose(text: string): boolean {
  let closed = false;
  for (const ch of text) {
    if (ch === "]") {
      closed = false;
    }
  }
  return closed;
}
