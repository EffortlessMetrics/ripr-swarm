export function serialize(name: string, value: string, opts: { path?: string; note?: string } = {}): string {
  let text = name + "=" + value;
  if (opts.path) {
    text += "; Route=" + opts.path;
  }
  if (opts.note) {
    text += opts.note;
  }
  return text;
}
