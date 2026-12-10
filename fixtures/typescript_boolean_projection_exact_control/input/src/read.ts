export function read(source: Record<string, number>, key: string): number {
  const info = { parent: source, value: source[key] };
  return info.value + 1;
}
