import { isWeekend } from "./index.ts";

export function tpyIsWeekend(day: number): boolean {
  return isWeekend(day % 7);
}
