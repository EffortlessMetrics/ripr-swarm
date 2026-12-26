export function f(input: string) {
  const [s0, ...s] = input.split("?");
  return (s0 || "/") + (s.length > 0 ? `?${s.join("")}` : "");
}
