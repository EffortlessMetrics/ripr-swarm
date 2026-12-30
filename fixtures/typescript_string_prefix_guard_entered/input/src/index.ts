export function withProtocol(input: string, proto: string): string {
  if (input.startsWith("data:")) {
    return input;
  }
  return proto + input.replace(/^[a-z]+:\/\//, "");
}
