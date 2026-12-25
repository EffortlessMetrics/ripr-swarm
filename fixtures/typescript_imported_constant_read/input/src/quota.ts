import { LIMIT } from "./consts";

export function overLimit(count: number): boolean {
  return count > LIMIT;
}
