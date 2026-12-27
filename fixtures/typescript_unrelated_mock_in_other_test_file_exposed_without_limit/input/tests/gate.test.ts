import { expect, test } from "vitest";
import { isBulk } from "../src/gate";

test("ten is bulk", () => {
  expect(isBulk(10)).toBe(true);
});
