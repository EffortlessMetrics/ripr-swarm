export async function load(n: number): Promise<string> {
  if (n >= 50) {
    return "big";
  }
  return "ok";
}
