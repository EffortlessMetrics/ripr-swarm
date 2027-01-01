import { test, expect } from "vitest";
import { isTyped } from "../src/is";

test("typed", () => {
  expect(isTyped(new Uint8Array())).toBe(true);
  expect(isTyped([])).toBe(false);
});
