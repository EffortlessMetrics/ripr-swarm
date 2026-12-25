import { isPlain } from "./plain";

export function isFull(payload: any): boolean {
  return isPlain(payload) || Object.keys(payload).length > 0;
}
