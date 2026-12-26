import { it, expect } from "vitest";
import { tier } from "../src/m";

function check(p: number, vip: boolean, want: string) {
  expect(tier(p, vip)).toBe(want);
}
it("t", () => {
  check(5, false, "base5");
});
