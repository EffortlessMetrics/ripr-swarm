import { it, expect } from "vitest";
import { same } from "../src/same";

it("matches equal values", () => {
  expect(same(1, 1)).toBe(true);
});
