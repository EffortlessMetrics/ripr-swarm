import { expect, it } from "vitest";
import { allowed, fits } from "../src/fits";

it("takes a small size", () => {
  expect(fits(3, 5)).toBe(true);
});

it("allows a size", () => {
  expect(allowed(4, 5)).toBe(true);
});
