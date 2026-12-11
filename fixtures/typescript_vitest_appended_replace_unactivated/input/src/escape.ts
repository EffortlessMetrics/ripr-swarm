export function escapeText(text: string): string {
  return text.replace(/&/g, "&amp;").replace(/~/g, "&#126;");
}
