import { it, expect } from "vitest";
import { price } from "../src/m";

it("t", () => {
  expect(price({ price: 4 })).toBe(4);
});
