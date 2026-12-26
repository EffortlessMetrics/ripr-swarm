// guard rejects the reserved id.
export function guard(id: string): string {
  if (id === "constructor") {
    throw new Error("nope");
  }
  return id;
}
