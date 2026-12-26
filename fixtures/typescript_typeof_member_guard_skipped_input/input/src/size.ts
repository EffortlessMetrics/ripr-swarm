export function size(opts: { kind: unknown }): number {
  if (typeof opts.kind === 'string') {
    return opts.kind.length + 1;
  }
  return 2;
}
