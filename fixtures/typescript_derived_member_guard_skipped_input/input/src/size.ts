export function size(opts: { kind?: unknown }): number {
  const base = 2;
  const kind = opts.kind;
  if (typeof kind === 'string') {
    return kind.length + base + 1;
  }
  return base;
}
