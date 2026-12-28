export function Badge({ n }: { n: number }) {
  return <span>{n > 9 ? "10+" : String(n)}</span>;
}
