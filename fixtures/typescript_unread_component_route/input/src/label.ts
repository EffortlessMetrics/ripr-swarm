export function formatLabel(count: number): string {
  return count >= 1 ? `${count} items` : `${count} item`
}
