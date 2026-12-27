import { it, expect } from "vitest";
import { ordered } from "../src/m";

it("t", () => {
  expect(ordered([3, 1, 2])).toEqual([1, 2, 3]);
});
