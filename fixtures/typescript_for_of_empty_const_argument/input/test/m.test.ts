import { it, expect } from "vitest";
import { sum } from "../src/m";

it("t", () => {
  const empty: number[] = [];
  expect(sum(empty)).toBe(0);
});
