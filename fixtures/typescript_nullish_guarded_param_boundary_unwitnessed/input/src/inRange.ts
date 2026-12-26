export function inRange(value: number, minimum: number, maximum?: number): boolean {
  if (maximum == null) {
    maximum = minimum;
    minimum = 0;
  }
  return minimum <= value && value <= maximum;
}
