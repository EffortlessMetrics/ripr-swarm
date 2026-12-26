import { expect, it } from "vitest";
import { f } from "../src/f";
it("checks the result", () => {
  expect(f(-1)).toBe(0);
});
