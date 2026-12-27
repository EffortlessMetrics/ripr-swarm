import { expect, it } from "vitest";
import { g } from "./g";

it("adds one to the double", () => {
  expect(g(5)).toBe(11);
});
