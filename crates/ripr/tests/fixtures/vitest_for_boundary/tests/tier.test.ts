import { test, expect } from "vitest";
import { tier } from "../src/tier";

test.for<[number, string]>([[49, "basic"], [50, "basic"], [51, "gold"]])("tier %i", ([score, expected]) => {
  expect(tier(score)).toBe(expected);
});
