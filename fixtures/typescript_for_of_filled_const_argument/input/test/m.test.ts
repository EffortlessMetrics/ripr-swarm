import { it, expect } from "vitest";
import { sum } from "../src/m";

it("t", () => {
  const xs: number[] = [1];
  expect(sum(xs)).toBe(3);
});
