export function side(...parts: string[]): string {
  let depth = 0;
  for (const part of parts) {
    depth += part.normalize() === ".." ? -1 : 1;
  }
  if (depth > 0) {
    return "inside";
  }
  return "outside";
}
