export function tzOffset(minutes: number | undefined): number {
  if (minutes === undefined) {
    return 0;
  }
  return -minutes;
}
