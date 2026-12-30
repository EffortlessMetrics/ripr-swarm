export function label(value?: string | null): string {
  let text = "";
  text = value === null ? "none" : "some";
  return text;
}
