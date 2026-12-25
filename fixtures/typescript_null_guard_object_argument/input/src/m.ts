export function label(u: { name: string } | null): string {
  if (u === null) {
    return "nobody";
  }
  return u.name;
}
