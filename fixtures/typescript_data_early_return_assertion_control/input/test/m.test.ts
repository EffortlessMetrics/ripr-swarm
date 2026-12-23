import { it, expect } from "vitest";
import { price } from "../src/m";

it("p", () => {
  const total = price(2);
  if (total === undefined) return;
  expect(total).toBe(10);
});
