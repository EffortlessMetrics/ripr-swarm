export function slugify(s: string, opts: { sep?: string; lower?: boolean } = {}) {
  const lower = opts.lower ?? false;
  return lower ? s.toLowerCase() : s;
}
