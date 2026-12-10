export function isKnownPrefix(start: string): boolean {
  return ["./", "../", ".../"].some((prefix) => prefix.startsWith(start));
}
