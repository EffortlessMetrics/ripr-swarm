export function f(value: string): string {
  const text = value.trim();
  if (text.length < 3) {
    return "short";
  }
  return text;
}
