export function ids(rows: { id: number; at: number }[]): number[] {
  return rows.toSorted((a, b) => b.at - a.at).map((row) => row.id);
}
