import { expect, it } from "vitest";
import { g } from "./g";

it("adds one", () => {
  expect(g(3)).toBe(7);
});
