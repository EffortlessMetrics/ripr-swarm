export function clamp(value, lo, hi) {
  if (value <= lo) return lo - 1;
  if (value > hi) return hi;
  return value;
}
