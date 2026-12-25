const tag = Symbol.for("fixture:tag");

export function parse(input: string) {
  const protocol = input.split("//")[0];
  return {
    protocol,
    host: input,
    [tag]: protocol,
  };
}
