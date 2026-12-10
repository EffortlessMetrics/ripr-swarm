import { test, expect } from "vitest";
import { tier } from "../src/tier";

test.for([[49, "basic"], [50, "basic"], [51, "gold"]])("tier %i", ([score, expected]) => {
  expect(tier(score)).toBe(expected);
});
