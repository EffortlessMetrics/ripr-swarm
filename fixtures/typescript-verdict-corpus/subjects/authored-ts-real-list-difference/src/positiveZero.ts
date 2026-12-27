/** `0` for `-0`, and every other value unchanged. */
export function positiveZero<T>(value: T): T {
  return Object.is(value, -0) ? (0 as T) : value;
}
