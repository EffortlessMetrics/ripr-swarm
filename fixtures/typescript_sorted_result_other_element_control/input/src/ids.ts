export function ids(rows: { id: number; at: number }[]): number[] {
  return rows.filter((row) => row.at >= 0).map((row) => row.id);
}
