export function area(w: number, h: number): number {
  if (w < 0) {
    throw new RangeError("width is below zero");
  }
  return w * h;
}
