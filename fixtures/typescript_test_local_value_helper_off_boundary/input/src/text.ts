export function badgeText(n: number): string {
  return n > 9 ? "10+" : String(n);
}
