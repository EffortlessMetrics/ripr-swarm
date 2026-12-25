export function label(n: number): string {
  if (n > 0) {
    return 'pos:' + n
  }
  return 'none'
}
