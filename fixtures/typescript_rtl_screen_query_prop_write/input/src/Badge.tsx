export function Badge({ n }: { n: number }) {
  n >>= 1;
  return <span>{n > 9 ? "10+" : n + "+"}</span>;
}
