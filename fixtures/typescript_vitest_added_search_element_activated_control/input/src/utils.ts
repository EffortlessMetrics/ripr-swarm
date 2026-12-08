export function isRelative(inputString: string) {
  return ["./", "../", ".../"].some((prefix) => inputString.startsWith(prefix));
}
