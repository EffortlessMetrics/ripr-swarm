import { it, expect } from "vitest";
import { tier } from "../src/m";

it.each([
  [5, false, "base5"],
  [6, false, "base6"],
])("%i", (p, vip, want) => {
  expect(tier(p, vip)).toBe(want);
});
