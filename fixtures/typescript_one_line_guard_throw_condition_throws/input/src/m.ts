export function guard(o: any, id: string): string {
  if (o.x || id === "constructor") throw new TypeError("no");
  return id;
}
