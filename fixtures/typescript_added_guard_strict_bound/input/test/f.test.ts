import { expect, it } from "vitest";
import { f } from "../src/f";
it("checks the result", () => {
  expect(f(100)).toBe(200);
});
