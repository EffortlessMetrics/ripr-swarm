export function guard(id: string): string {
  if (id === "constructor") throw new Error("no", { cause: 2 });
  return id;
}
