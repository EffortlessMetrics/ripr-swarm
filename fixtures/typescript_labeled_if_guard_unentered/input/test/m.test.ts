import { it, expect } from "vitest";
import { tier } from "../src/m";

it("tier", () => {
  expect(tier(5, false)).toBe("base5");
  expect(tier(6, false)).toBe("base6");
});
