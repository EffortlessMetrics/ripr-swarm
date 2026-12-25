export function flags(httpOnly?: boolean): string {
  return httpOnly ? "; HttpOnly" : "";
}
