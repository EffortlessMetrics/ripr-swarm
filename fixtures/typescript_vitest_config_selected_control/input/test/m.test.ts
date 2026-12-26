import { it, expect } from "vitest";
import { price } from "../src/m";

it("p", () => {
  expect(price(2)).toBe(10);
});
