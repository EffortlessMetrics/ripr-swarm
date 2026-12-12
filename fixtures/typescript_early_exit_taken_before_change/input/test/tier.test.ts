import { it, expect } from "vitest";
import { tier } from "../src/tier";

it("names the tier", () => {
  expect(tier(5)).toBe("base5");
});
