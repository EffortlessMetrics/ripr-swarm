import { it, expect } from "vitest";
import { sum } from "../src/m";

it("t", () => {
  expect(sum([1, 2])).toBe(6);
});
