export default function inspectNumber(n: number): string {
  if (n === 0) {
    return 1 / n === Infinity ? '-0' : '+0'
  }
  return String(n)
}
