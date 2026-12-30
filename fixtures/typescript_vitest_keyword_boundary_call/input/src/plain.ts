export function isPlain(value: unknown): boolean {
  if (value === "a" || value === null) {
    return true;
  }
  return false;
}
