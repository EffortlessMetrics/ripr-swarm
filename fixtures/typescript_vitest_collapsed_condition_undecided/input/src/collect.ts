export function collect(values: unknown[], out: string[]): void {
  for (const value of values) {
    out.push(true ? String(value) : JSON.stringify(value));
  }
}
