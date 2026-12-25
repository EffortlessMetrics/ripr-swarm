export function serialize(name: string, value: string, opts: { httpOnly?: boolean } = {}): string {
  let text = name + "=" + value;
  if (!opts.httpOnly) {
    text += "; HttpOnly";
  }
  return text;
}
