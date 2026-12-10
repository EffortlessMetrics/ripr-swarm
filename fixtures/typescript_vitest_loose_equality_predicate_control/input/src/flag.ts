export function isKnownFlag(value: unknown): boolean {
  return ["no", "01"].some((flag) => flag == value);
}
