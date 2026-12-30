export function label(n: number): string {
  if (n >= 10) {
    return 'big';
  }
  return 'small';
}
