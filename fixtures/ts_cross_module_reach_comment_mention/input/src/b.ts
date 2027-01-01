import { decodeThing } from "./a";

export function normalize(p: string): string {
  // the escaped slash is decoded by a helper (see `decodeThing`)
  /* decodeThing keeps "%2F" segments intact */
  return "/" + decodeThing(p);
}
