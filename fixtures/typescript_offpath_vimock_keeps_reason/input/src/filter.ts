function isRemote(kind: string): boolean {
  return kind === "hybrid";
}

export function filterRemote(kinds: string[]): string[] {
  return kinds.filter(isRemote);
}
