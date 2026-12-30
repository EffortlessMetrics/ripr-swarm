export function missing(key: string): unknown {
  return undefined
}

export function label(): { kind: string } {
  return { kind: 'a' as const }
}

export function next(n?: number): number {
  return n + 1
}

export function price(total: number): number {
  if (total >= 100) {
    return (total as any) - 10
  }
  return total
}
