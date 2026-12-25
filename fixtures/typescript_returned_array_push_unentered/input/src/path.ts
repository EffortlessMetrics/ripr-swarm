export function toPath(s: string): string[] {
  const result: string[] = [];
  for (const part of s.split(".")) {
    if (part.startsWith("[")) {
      result.push(part.slice(1, 3));
      continue;
    }
    result.push(part);
  }
  return result;
}
