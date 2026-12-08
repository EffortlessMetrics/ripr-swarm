import { expect, it } from "vitest";
import { day } from "../src/day";
it("day", () => {
  const result = day(0);
  expect(result).toBe(1);
});
