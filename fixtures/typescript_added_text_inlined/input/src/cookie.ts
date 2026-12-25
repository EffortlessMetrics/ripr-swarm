import { flags } from "./flags";

export function serialize(name: string, value: string, httpOnly?: boolean): string {
  let text = name + "=" + value;
  if (httpOnly) {
    text += "; HttpOnly";
  }
  return text;
}
