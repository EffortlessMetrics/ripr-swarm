import { test, expect } from "vitest";
import { isKnown } from "../src/known";

test("isKnown", () => {
  expect(isKnown("ALPHA")).toBe(true);
  expect(isKnown("gamma")).toBe(false);
});
