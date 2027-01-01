export function f(s: string): string {
  return s.replace(/[a-z]+/g, (m, offset, all) => {
    const last = m.length + offset > all.length;
    return last ? m.toUpperCase() : m;
  });
}
