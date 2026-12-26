function deny(): never {
  throw new Error("no");
}
export function guard(id: string): string {
  deny();
  if (id === "constructor") throw new Error("nope");
  return id;
}
