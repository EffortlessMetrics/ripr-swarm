export function withProtocol(input: string, protocol: string): string {
  if (input.startsWith("data:")) return input;
  return protocol + input;
}
