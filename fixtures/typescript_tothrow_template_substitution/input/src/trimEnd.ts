export function trimEnd(str: string, chars: string): string {
  if (chars.length !== 1) {
  }
  let end = str.length;
  while (end > 0 && str[end - 1] === chars) {
    end--;
  }
  return str.substring(0, end);
}
