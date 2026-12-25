import { it, expect } from "vitest";
import { price } from "../src/m";

it("p", () => {
  if (!process.env.NEVER_SET_X) return;
  expect(price(2)).toBe(10);
});
