import { it, expect } from "vitest";
import { price } from "../src/m";

it.only("pins the price", () => {
  expect(price(2)).toBe(6);
});

it("other", () => {
  expect(1).toBe(1);
});
