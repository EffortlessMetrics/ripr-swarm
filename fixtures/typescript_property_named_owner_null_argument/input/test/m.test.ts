import { it, expect } from "vitest";
import { price } from "../src/m";

it("t", () => {
  expect(price(null)).toBe(0);
});
