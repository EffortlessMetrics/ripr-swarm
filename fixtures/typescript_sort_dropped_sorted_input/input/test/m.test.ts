import { it, expect } from "vitest";
import { ordered } from "../src/m";

it("t", () => {
  expect(ordered([1, 2, 3])).toEqual([1, 2, 3]);
});
