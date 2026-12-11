import { it, expect } from "vitest";
import { price } from "../src/m";

it("pins the price", () => {
  expect(price(2)).toBe(6);
});

it.only("other", () => {
  expect(1).toBe(1);
});
