export function isKnown(name: string): boolean {
  return ["alpha", "beta"].includes(name.toLowerCase());
}
